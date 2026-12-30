// made in Kim.T.W. 수정일 : 2026-12-30
//! 프린터 창 (UI-2, 9.0.23 `fe_prn.inc`·`fe_prnview.inc`·`fe_basic.inc` — 빠진기능표 U-12).
//!
//! - [`to_text`]: 인쇄 바이트 → 텍스트(.txt): ESC + 한 바이트(글꼴·줄 간격 명령)와 CR 은 버리고, LF·FF 는 CR LF, TAB·0x20 이상은 그대로 (9.0.23 `prn_flush`).
//! - [`save_job`]: 인쇄 내용을 USB `Printer/PRN_####.txt|.prn` 중 없는 첫 이름에 쓴다(없는 폴더는 길이 만듦). 쓰기가 안 되면 이유를 돌려준다.
//! - [`save_basic`]: BASIC 프로그램 글을 `BASIC/BASIC_####.txt` 에 쓴다 (`basictxt` 로 바꾼 것, 9.0.23 `bas_save_to` 의 자동 이름 꼴).
//! - [`PrnView`]: 인쇄한 용지 보기 — 아직 저장 전인 인쇄 내용을 쪽(FF)별 글로 보여 주고 스크롤한다(9.0.23 은 종이 그림으로 그림; 여기는 글 미리보기).
//!   키: ↑/↓·PgUp/PgDn·Home/End 스크롤 · ←/→ 앞·뒤 쪽 · Esc/Enter 닫기.
//!   한계: 그림(.png)으로 저장·확대/축소·한글 모아쓰기 토글은 이 창에 없다.

use crate::browse_ui::{DARK, Scale, bar, frame as card, keys, rect};
use crate::font::Font;
use crate::lang::{S, tr};
use crate::menu::Listing;
use crate::overlay::Canvas;
use crate::status;
use crate::toolwin::Ptr;
use crate::printpage::{self, INK, Info, Opts, PAPER_BYTES, W};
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

/// `dir/PREFIX0001.ext` … 중 없는 첫 이름에 `data` 를 쓴다. 부팅 볼륨(0 번)에 쓴다. 돌려주는 것 = 쓴 이름
fn save_next(h: &mut dyn ToolHost, dir: &str, prefix: &str, ext: &str, data: &[u8]) -> Result<Txt<64>, HostRes> {
    save_free(h, dir, prefix, ext, "", data)
}

/// [`save_next`], 단 같은 번호의 `twin` 확장자 파일도 없는 번호를 고른다 (짝으로 쓰는 파일이 남의 것을 덮지 않게)
fn save_free(h: &mut dyn ToolHost, dir: &str, prefix: &str, ext: &str, twin: &str, data: &[u8]) -> Result<Txt<64>, HostRes> {
    h.vol_select(0);
    if !h.can_write() {
        return Err(HostRes::ReadOnly);
    }
    for k in 1..10000u32 {
        let mut name = Txt::<40>::new();
        let mut other = Txt::<40>::new();
        name.push(prefix);
        let mut d = [b'0'; 4];
        let mut v = k;
        for slot in d.iter_mut().rev() {
            *slot = b'0' + (v % 10) as u8;
            v /= 10;
        }
        name.push(core::str::from_utf8(&d).unwrap_or("0000"));
        other.push(name.as_str()).push(twin);
        name.push(ext);
        let mut buf = [0u8; io_svc::PATH_MAX];
        if !twin.is_empty()
            && let Some(n) = crate::menu::join(dir, other.as_str(), &mut buf)
            && core::str::from_utf8(&buf[..n]).is_ok_and(|p| h.size(p).is_some())
        {
            continue;
        }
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
        let name = save_free(h, "Printer", "PRN_", ".txt", ".prn", &work[..n])?;
        // 그림·꾸밈 명령은 글 파일에 남지 않으므로 원본도 같은 번호로 (보관함에서 다시 볼 때)
        if raw.contains(&0x1B)
            && let Some((num, _)) = parse_name(name.as_str())
        {
            let _ = h.write_all(job_name(num, ".prn").as_str(), raw);
        }
        Ok(name)
    } else {
        save_free(h, "Printer", "PRN_", ".prn", ".txt", raw)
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

/// 탭 구멍 띠 너비 (점, 0.75 inch)
const STRIP: usize = 90;
/// 화면에서 첫 쪽 위에 두는 여백 (줄)
const TOP: usize = 36;
/// 인쇄 머리 한 줄의 높이 (점 줄)
const BAND_ROWS: usize = 12;
/// 창이 받아 두는 인쇄 바이트
pub const RAW_MAX: usize = 512 << 10;
/// PNG·PDF·텍스트를 만드는 자리 (PDF 는 다섯 쪽이 통째로)
const WORK: usize = PAPER_BYTES + (64 << 10);
/// MSX 화면 그림 (512 x 줄 수의 두 배, 줄마다 앞에 한 바이트 + RGB — PNG 원시 줄 꼴)
const SCREEN_MAX: usize = (512 * 3 + 1) * 480;
/// 창이 빌려야 하는 메모리: 점 종이 · 받은 바이트 · 파일을 만들 자리 · MSX 화면 그림
pub const VIEW_BYTES: usize = PAPER_BYTES + RAW_MAX + WORK + SCREEN_MAX;
/// 전체 화면과 작은 모니터를 오가는 시간
const ANIM_MS: u32 = 450;
/// 보관함에 두는 저장한 용지 수
const KEEP: usize = 48;

/// 설정 비트 (설정 파일 `PrnView`)
pub const F_INSTANT: u8 = 1;
pub const F_STRIPE: u8 = 2;
pub const F_MONO: u8 = 4;
pub const F_JAMO: u8 = 8;
pub const F_LONG: u8 = 16;
/// 구멍 띠·접는 선 없이 (화면·PDF·그림)
pub const F_CLEAN: u8 = 32;
/// [`ToolWin::result_bits`] 에만: 동작음 켬
pub const F_SOUND: u8 = 64;

/// 종이 · 줄무늬 · 구멍 띠 · 접는 선 · 구멍 색
const PAPER: [u8; 3] = [0xf6, 0xf4, 0xec];
const GREEN: [u8; 3] = [0xe2, 0xef, 0xdf];
const BANDC: [u8; 3] = [0xee, 0xeb, 0xe0];
const CREASE: [u8; 3] = [0xc0, 0xbc, 0xac];
const HOLE: [u8; 3] = [0x20, 0x24, 0x3c];

/// 창을 여는 값
#[derive(Clone, Copy)]
pub struct Setup<'c> {
    /// 아직 저장 전(인쇄 중)인가
    pub live: bool,
    /// 한글 기종
    pub korean: bool,
    /// 기종 BIOS 의 8x8 글꼴표
    pub cg: Option<&'c [u8; 2048]>,
    /// 설정 비트 (`F_*`)
    pub flags: u8,
    /// 동작음(I-O) 채널이 켜져 있는가
    pub sound: bool,
}

fn job_name(num: u16, ext: &str) -> Txt<40> {
    let mut t = Txt::new();
    t.push("Printer/PRN_");
    let mut d = [b'0'; 4];
    let mut v = num;
    for slot in d.iter_mut().rev() {
        *slot = b'0' + (v % 10) as u8;
        v /= 10;
    }
    t.push(core::str::from_utf8(&d).unwrap_or("0000")).push(ext);
    t
}

/// `PRN_0012.prn` → (12, 원본인가)
fn parse_name(n: &str) -> Option<(u16, bool)> {
    let b = n.as_bytes();
    if b.len() != 12 || !b[..4].eq_ignore_ascii_case(b"PRN_") {
        return None;
    }
    let prn = b[8..].eq_ignore_ascii_case(b".prn");
    if !prn && !b[8..].eq_ignore_ascii_case(b".txt") {
        return None;
    }
    let num = b[4..8].iter().try_fold(0u16, |v, &c| c.is_ascii_digit().then(|| v * 10 + u16::from(c - b'0')))?;
    Some((num, prn))
}

/// 파일에 차례로 쓰기 (넘치면 버림)
struct Out<'a> {
    b: &'a mut [u8],
    n: usize,
}
impl Out<'_> {
    fn put(&mut self, v: &[u8]) {
        let k = v.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&v[..k]);
        self.n += k;
    }
}
impl core::fmt::Write for Out<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.put(s.as_bytes());
        Ok(())
    }
}

/// PDF 쪽(756 x `h`)의 구멍 띠·구멍·접는 점선
fn page_edges(o: &mut Out<'_>, h: usize) {
    use core::fmt::Write;
    let _ = write!(o, "0.933 0.922 0.878 rg 0 0 54 {h} re 702 0 54 {h} re f 0.125 0.141 0.235 rg ");
    // 원 = 베지에 네 조각 (반지름 5.4)
    for k in 0..h / 36 {
        let y = (h - 36 * k - 18) as f32;
        for x in [27.0f32, 729.0] {
            let (r, q) = (5.4f32, 2.98f32);
            let _ = write!(o, "{:.1} {y:.1} m {:.1} {:.1} {:.1} {:.1} {x:.1} {:.1} c {:.1} {:.1} {:.1} {:.1} {:.1} {y:.1} c ", x + r, x + r, y + q, x + q, y + r, y + r, x - q, y + r, x - r, y + q, x - r);
            let _ = write!(o, "{:.1} {:.1} {:.1} {:.1} {x:.1} {:.1} c {:.1} {:.1} {:.1} {:.1} {:.1} {y:.1} c f ", x - r, y - q, x - q, y - r, y - r, x + q, y - r, x + r, y - q, x + r);
        }
    }
    let _ = write!(o, "0.75 0.74 0.67 RG 0.6 w [4 4] 0 d 54 0 m 54 {h} l 702 0 m 702 {h} l S ");
}

/// 종이의 `rows` 줄씩을 담은 PDF (쪽마다 4 비트 색표 그림, 압축 없음). 쪽 = 종이 9 inch 폭 + 사방 0.5 inch 여백. 돌려주는 것 = 길이
fn pdf(paper: &[u8], pages: &[u16], mono: bool, holes: bool, out: &mut [u8]) -> usize {
    use core::fmt::Write;
    let mut o = Out { b: out, n: 0 };
    // 객체: 1 목록, 2 쪽 묶음, 쪽마다 3 개(쪽·그리기·그림)
    let mut at = [0usize; 2 + 3 * printpage::PAGES];
    let np = pages.len().min(printpage::PAGES);
    let _ = o.write_str("%PDF-1.4\n");
    at[0] = o.n;
    let _ = o.write_str("1 0 obj <</Type/Catalog/Pages 2 0 R>> endobj\n");
    at[1] = o.n;
    let _ = o.write_str("2 0 obj <</Type/Pages/Kids[");
    for k in 0..np {
        let _ = write!(o, "{} 0 R ", 3 + 3 * k);
    }
    let _ = writeln!(o, "]/Count {np}>> endobj");
    let mut row = 0;
    for (k, &len) in pages[..np].iter().enumerate() {
        let (pg, len) = (3 + 3 * k, usize::from(len));
        at[2 + 3 * k] = o.n;
        let _ = writeln!(o, "{pg} 0 obj <</Type/Page/Parent 2 0 R/MediaBox[0 0 {} {}]/Resources<</XObject<</P {} 0 R>>>>/Contents {} 0 R>> endobj", if holes { 756 } else { 720 }, len + 72, pg + 2, pg + 1);
        let mut draw = [0u8; 12 << 10];
        let used = {
            let mut d = Out { b: &mut draw, n: 0 };
            let _ = write!(d, "q 648 0 0 {len} {} 36 cm /P Do Q ", if holes { 54 } else { 36 });
            // 그림 뒤에 그려야 접는 점선이 가려지지 않음
            if holes {
                page_edges(&mut d, len + 72);
            }
            d.n
        };
        at[3 + 3 * k] = o.n;
        let _ = writeln!(o, "{} 0 obj <</Length {used}>> stream", pg + 1);
        o.put(&draw[..used]);
        let _ = writeln!(o, "\nendstream endobj");
        at[4 + 3 * k] = o.n;
        let _ = write!(o, "{} 0 obj <</Type/XObject/Subtype/Image/Width {W}/Height {len}/BitsPerComponent 4/ColorSpace[/Indexed/DeviceRGB {} <FFFFFF", pg + 2, INK.len());
        for c in &INK {
            let c = if mono { INK[0] } else { *c };
            let _ = write!(o, "{:02X}{:02X}{:02X}", c[0], c[1], c[2]);
        }
        let _ = writeln!(o, ">]/Length {}>> stream", len * W / 2);
        o.put(&paper[row * W / 2..][..len * W / 2]);
        let _ = o.write_str("\nendstream endobj\n");
        row += len;
    }
    let (xref, n) = (o.n, 2 + 3 * np);
    let _ = writeln!(o, "xref\n0 {}\n0000000000 65535 f ", n + 1);
    for &a in &at[..n] {
        let _ = writeln!(o, "{a:010} 00000 n ");
    }
    let _ = writeln!(o, "trailer <</Size {}/Root 1 0 R>>\nstartxref\n{xref}\n%%EOF", n + 1);
    o.n
}

/// 인쇄 면의 바탕·구멍 띠 색 말고 창에서 쓰는 색
const PANEL: [u8; 3] = [0x2e, 0x36, 0x66];
const PANEL_ON: [u8; 3] = [0x3c, 0x45, 0x7e];
const FOCUS: [u8; 3] = [0xff, 0xb0, 0x30];
const WHITE: [u8; 3] = [0xe8, 0xea, 0xf4];
const DIM: [u8; 3] = [0x96, 0xa0, 0xc4];
const GREENTX: [u8; 3] = [0x5c, 0xd6, 0x98];
const BLUE: [u8; 3] = [0x33, 0x78, 0xe0];
const DARKTX: [u8; 3] = [0x2a, 0x20, 0x0c];

/// 설정 줄 수
const ROWS: usize = 12;

/// 마우스로 누르는 곳
#[derive(Clone, Copy, PartialEq, Eq)]
enum Hit {
    Row(u8),
    Sheet(u8),
    /// 아래 단추 = 그 키를 누른 것과 같음
    Key(u8),
    Paper,
}

/// 보관함의 용지 그림: 첫 줄 글과 줄마다의 길이
#[derive(Clone, Copy, Default)]
struct Peek {
    title: [u8; 30],
    tl: u8,
    lines: [u8; 7],
}

impl Peek {
    fn of(text: &[u8]) -> Self {
        let mut p = Peek::default();
        for (k, line) in text.split(|&b| b == b'\n').filter(|l| l.iter().any(|&b| b > 0x20)).take(7).enumerate() {
            let s = core::str::from_utf8(line).unwrap_or_else(|e| core::str::from_utf8(&line[..e.valid_up_to()]).unwrap_or(""));
            let s = s.trim();
            if p.tl == 0 {
                for ch in s.chars().filter(|c| !c.is_control()) {
                    let n = usize::from(p.tl);
                    if n + ch.len_utf8() > p.title.len() {
                        break;
                    }
                    ch.encode_utf8(&mut p.title[n..]);
                    p.tl += ch.len_utf8() as u8;
                }
            }
            p.lines[k] = s.len().clamp(1, 40) as u8;
        }
        p
    }

    fn title(&self) -> &str {
        core::str::from_utf8(&self.title[..usize::from(self.tl)]).unwrap_or("")
    }
}

/// 저장해 둔 용지 (`Printer/PRN_####`)
#[derive(Clone, Copy, Default)]
struct Saved {
    num: u16,
    /// 원본(`.prn`)이 있는가 — 없으면 글(`.txt`)만
    prn: bool,
    txt: bool,
    peek: Peek,
}

/// 인쇄 용지 창: 프린터가 찍은 점 모양 그대로 보여 준다. 왼쪽 = 뽑은 용지 보관함, 오른쪽 = 설정, 아래 = 저장 단추
pub struct PrnView<'a> {
    paper: &'a mut [u8],
    raw: &'a mut [u8],
    work: &'a mut [u8],
    /// 작게 보여 줄 MSX 화면 · 그 크기 · 바뀌었는지 보는 합
    screen: &'a mut [u8],
    screen_wh: (u32, u32),
    screen_sum: u64,
    /// 전체 MSX 화면 자리 · 모니터 안 화면 자리 · 오가는 움직임 (시작 ms, 닫는 중)
    full: (u32, u32, u32, u32),
    mon: (u32, u32, u32, u32),
    anim: Option<(u32, bool)>,
    anim_p: u32,
    closed: bool,
    /// 인쇄 모음에서 이미 받은 길이
    seen: usize,
    /// `raw` 에 든 용지의 길이 · 지금 용지(열 때의 복사)의 길이
    n: usize,
    cur_n: usize,
    info: Info,
    /// 줄마다 점이 있는가 (빈 줄은 계산 없이 칠함) · 점이 있는 가장 오른쪽
    inked: [bool; printpage::H * printpage::PAGES],
    used_w: usize,
    cg: [u8; 2048],
    has_cg: bool,
    korean: bool,
    flags: u8,
    sound: bool,
    /// 화면 맨 위에 오는 종이 줄
    top: usize,
    /// 0 = 인쇄 너비에 맞춤, 1 = 1.4 배, 2 = 2 배
    zoom: u32,
    /// 화면에 들어가는 종이 줄 수 (그릴 때 정해짐)
    vis: usize,
    follow: bool,
    /// 차례로 찍는 중: 지금 줄의 첫 종이 줄과 머리의 가로 자리
    reveal: Option<(usize, usize)>,
    last_ms: u32,
    paused: bool,
    hex: bool,
    hex_top: usize,
    saved: [Saved; KEEP],
    ns: usize,
    current: Peek,
    /// 보관함에서 고른 칸 (0 = 지금 용지) · 연 칸
    sel: usize,
    open: usize,
    box_focus: bool,
    row: usize,
    del_armed: bool,
    /// 창에서 누른 줄·쪽 넘기기·초기화 (인쇄 중인 모음에 이어 붙임)
    fed: [u8; 64],
    nfed: usize,
    dropped: bool,
    hits: [(u32, u32, u32, u32, Hit); 48],
    nhit: usize,
    /// 종이를 끌 때의 앞 자리 · 화면 점 하나의 종이 줄(×1000)
    drag: Option<i32>,
    rows_per_px: u32,
    msg: Txt<400>,
    /// 아직 저장 전인가 (인쇄 중 표시)
    pub live: bool,
}

impl<'a> PrnView<'a> {
    /// `mem` = [`VIEW_BYTES`] 바이트 이상
    pub fn new(data: &[u8], s: Setup<'_>, mem: &'a mut [u8]) -> Self {
        let (paper, rest) = mem.split_at_mut(PAPER_BYTES);
        let (raw, rest) = rest.split_at_mut(RAW_MAX);
        let (work, screen) = rest.split_at_mut(WORK);
        let n = data.len().min(RAW_MAX / 2);
        raw[..n].copy_from_slice(&data[..n]);
        let mut v = Self {
            paper,
            raw,
            work,
            screen,
            screen_wh: (0, 0),
            screen_sum: 0,
            full: (0, 0, 0, 0),
            mon: (0, 0, 0, 0),
            anim: None,
            anim_p: 0,
            closed: false,
            seen: if s.live { n } else { 0 },
            n,
            cur_n: n,
            info: Info::default(),
            inked: [false; printpage::H * printpage::PAGES],
            used_w: 0,
            cg: s.cg.copied().unwrap_or([0; 2048]),
            has_cg: s.cg.is_some(),
            korean: s.korean,
            flags: s.flags,
            sound: s.sound,
            top: 0,
            zoom: 0,
            vis: 1,
            follow: true,
            reveal: None,
            last_ms: 0,
            paused: false,
            hex: false,
            hex_top: 0,
            saved: [Saved::default(); KEEP],
            ns: 0,
            current: Peek::default(),
            sel: 0,
            open: 0,
            box_focus: false,
            row: 0,
            del_armed: false,
            fed: [0; 64],
            nfed: 0,
            dropped: false,
            hits: [(0, 0, 0, 0, Hit::Paper); 48],
            nhit: 0,
            drag: None,
            rows_per_px: 1000,
            msg: Txt::new(),
            live: s.live,
        };
        v.render();
        v.peek_current();
        v.start_printing();
        v
    }

    /// 인쇄 중인 모음에 이어 붙일 바이트 · 지금 용지를 버렸는가 (닫은 뒤 껍데기가 읽음)
    pub fn fed(&self) -> &[u8] {
        &self.fed[..self.nfed]
    }

    fn render(&mut self) {
        self.info = if self.n == 0 {
            self.paper.fill(0);
            Info::default()
        } else {
            let o = Opts {
                korean: self.korean && self.flags & F_JAMO == 0,
                cg: self.has_cg.then_some(&self.cg),
                long: self.flags & F_LONG != 0,
            };
            printpage::render(&self.raw[..self.n], o, self.paper)
        };
        self.used_w = 0;
        for (y, f) in self.inked.iter_mut().enumerate() {
            let last = self.paper[y * W / 2..][..W / 2].iter().rposition(|&b| b != 0);
            *f = last.is_some();
            if let Some(b) = last {
                self.used_w = self.used_w.max((b + 1) * 2);
            }
        }
    }

    /// 창이 열린 동안 새로 인쇄된 것을 지금 용지에 붙임. `all` = 인쇄 모음 전체
    fn take(&mut self, all: &[u8]) -> bool {
        if all.len() < self.seen {
            self.seen = 0; // 저장되어 모음이 비었음
        }
        if all.len() == self.seen || self.open != 0 {
            return false;
        }
        // 저장한 뒤에 이어 찍으면 실물처럼 같은 종이에 이어서
        self.live = true;
        let k = (all.len() - self.seen).min((RAW_MAX / 2).saturating_sub(self.n));
        self.raw[self.n..self.n + k].copy_from_slice(&all[self.seen..self.seen + k]);
        self.n += k;
        self.seen = all.len();
        let head = self.info.head;
        self.render();
        self.peek_current();
        if self.flags & F_INSTANT == 0 {
            // 새로 찍힌 곳부터 차례로
            if self.reveal.is_none() {
                self.reveal = Some((head.saturating_sub(BAND_ROWS) / BAND_ROWS * BAND_ROWS, 0));
                self.last_ms = 0;
            }
        } else {
            self.follow = true;
        }
        true
    }

    /// 모니터 틀: 베이지 겉틀, 비스듬한 안쪽 면, 둥근 검은 화면 안에 MSX 화면
    fn draw_monitor(&mut self, c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32, w: u32, h: u32) {
        let (m, b) = (k.p(6), k.p(7));
        status::rrect(c, x, y, w, h, k.p(10), [0xd9, 0xd1, 0xc0]);
        // 비스듬한 면: 위는 어둡게, 아래는 밝게, 옆은 중간
        let (ix, iy, iw, ih) = (x + m, y + m, w - 2 * m, h - 2 * m);
        for d in 0..b {
            rect(c, ix + d, iy + d, iw - 2 * d, 1, [0x9c, 0x94, 0x84]);
            rect(c, ix + d, iy + ih - 1 - d, iw - 2 * d, 1, [0xef, 0xe9, 0xdc]);
            rect(c, ix + d, iy + d + 1, 1, ih - 2 * d - 2, [0xbd, 0xb5, 0xa4]);
            rect(c, ix + iw - 1 - d, iy + d + 1, 1, ih - 2 * d - 2, [0xc8, 0xc0, 0xaf]);
        }
        let (gx, gy, gw, gh) = (ix + b, iy + b, iw - 2 * b, ih - 2 * b);
        status::rrect(c, gx, gy, gw, gh, k.p(12), [0; 3]);
        let pad = k.p(5);
        self.mon = (gx + pad, gy + pad, gw - 2 * pad, gh - 2 * pad);
        if self.anim.is_none() {
            self.draw_screen(c, gx + pad, gy + pad, gw - 2 * pad, gh - 2 * pad);
        }
        // 전원 표시등
        status::rrect(c, x + w - k.p(18), y + h - k.p(5), k.p(10), k.p(4), 2, [0x4c, 0xd0, 0x80]);
    }

    /// 닫기: 모니터 화면이 전체로 커진 뒤에 닫힘. 움직이는 중에 또 누르면 바로
    fn close(&mut self) -> Flow {
        if self.full.2 == 0 || self.anim.is_some_and(|a| a.1) {
            return Flow::Close;
        }
        (self.anim, self.anim_p) = (Some((0, true)), 1000);
        Flow::Stay
    }

    /// 작게 줄인 MSX 화면
    fn draw_screen(&self, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32) {
        let (sw, sh) = self.screen_wh;
        rect(c, x, y, w, h, [0; 3]);
        if sw == 0 || sh == 0 {
            return;
        }
        for dy in 0..h {
            let row = &self.screen[(dy * sh / h * (sw * 3 + 1)) as usize + 1..][..(sw * 3) as usize];
            let (mut from, mut run) = (0, None);
            for dx in 0..=w {
                let col = (dx < w).then(|| {
                    let a = (dx * sw / w) as usize * 3;
                    let b = (((dx + 1) * sw / w) as usize * 3).max(a + 3);
                    let mut sum = [0u32; 3];
                    for px in row[a..b].as_chunks::<3>().0 {
                        for (s, &v) in sum.iter_mut().zip(px) {
                            *s += u32::from(v);
                        }
                    }
                    let n = ((b - a) / 3) as u32;
                    sum.map(|s| (s / n) as u8)
                });
                if col != run {
                    if let Some(r) = run {
                        rect(c, x + from, y + dy, dx - from, 1, r);
                    }
                    (from, run) = (dx, col);
                }
            }
        }
    }

    fn peek_current(&mut self) {
        let part = self.n.min(2048);
        let k = to_text(&self.raw[..part], self.work);
        self.current = Peek::of(&self.work[..k]);
    }

    /// 처음부터 차례로 찍어 보인다 (설정이 "바로"면 안 함)
    fn start_printing(&mut self) {
        let has = self.info.n > 0 && self.flags & F_INSTANT == 0;
        self.reveal = has.then_some((0, 0));
        self.paused = false;
        self.last_ms = 0;
        self.top = 0;
        self.follow = !has;
    }

    /// 담은 쪽 가운데 `k` 번째의 점 종이에서의 첫 줄
    fn page_row(&self, k: usize) -> usize {
        self.info.len[..k].iter().map(|&v| usize::from(v)).sum()
    }

    /// 여백까지 넣은 화면 종이의 높이
    fn tall(&self) -> usize {
        self.info.height + TOP
    }

    /// 화면 가운데에 걸친 쪽 (담은 쪽 가운데 번호)
    fn cur_page(&self) -> usize {
        let mid = (self.top + self.vis / 2).min(self.tall().saturating_sub(1));
        (0..self.info.n).find(|&k| mid < self.page_row(k + 1) + TOP).unwrap_or(self.info.n.saturating_sub(1))
    }

    fn scroll(&mut self, to: usize) {
        self.top = to.min(self.tall().saturating_sub(self.vis));
    }

    /// `Printer` 폴더의 저장한 용지를 새 번호 차례로
    fn scan(&mut self, h: &mut dyn ToolHost) {
        h.vol_select(0);
        let mut l = Listing::new();
        l.all = true;
        self.ns = 0;
        if !h.list("Printer", &mut l) {
            return;
        }
        for i in 0..l.len() {
            let Some((num, prn)) = parse_name(l.name(i)) else { continue };
            let k = self.saved[..self.ns].iter().position(|s| s.num <= num).unwrap_or(self.ns);
            if k == self.ns || self.saved[k].num != num {
                if k >= KEEP {
                    continue;
                }
                self.ns = (self.ns + 1).min(KEEP);
                self.saved.copy_within(k..self.ns - 1, k + 1);
                self.saved[k] = Saved { num, ..Saved::default() };
            }
            if prn {
                self.saved[k].prn = true;
            } else {
                self.saved[k].txt = true;
            }
        }
        // 보이는 몇 장만 글을 읽어 그림에 씀 (작은 파일만)
        for k in 0..self.ns.min(8) {
            if !self.saved[k].txt {
                continue;
            }
            let name = job_name(self.saved[k].num, ".txt");
            let size = h.size(name.as_str()).map_or(0, |v| v as usize);
            if (1..=8192).contains(&size) && h.read_all(name.as_str(), size, &mut self.work[..size]) {
                self.saved[k].peek = Peek::of(&self.work[..size]);
            }
        }
    }

    /// 보관함 칸 `k` 를 연다 (0 = 지금 용지)
    fn open_job(&mut self, k: usize, h: &mut dyn ToolHost) {
        if k == self.open {
            return;
        }
        if self.open == 0 {
            // 지금 용지는 `raw` 끝에 옮겨 둠
            self.cur_n = self.n;
            self.raw.copy_within(..self.n, RAW_MAX - self.n);
        }
        if k == 0 {
            let keep = self.cur_n;
            self.raw.copy_within(RAW_MAX - keep.., 0);
            self.n = keep;
        } else {
            let s = self.saved[k - 1];
            let name = job_name(s.num, if s.prn { ".prn" } else { ".txt" });
            h.vol_select(0);
            let room = RAW_MAX - self.cur_n;
            let size = h.size(name.as_str()).map_or(0, |v| (v as usize).min(room));
            if size == 0 || !h.read_all(name.as_str(), size, &mut self.raw[..size]) {
                self.msg = result_text(S::PrnSaved, S::PrnFail, &Err(HostRes::Fail));
                if self.open == 0 {
                    return;
                }
                self.open = 0;
                let keep = self.cur_n;
                self.raw.copy_within(RAW_MAX - keep.., 0);
                self.n = keep;
                self.render();
                return;
            }
            self.n = size;
        }
        self.open = k;
        self.hex_top = 0;
        self.render();
        self.follow = true;
        self.reveal = None;
    }

    fn save(&mut self, h: &mut dyn ToolHost, ext: &str) {
        if self.info.n == 0 {
            return;
        }
        h.vol_select(0);
        let r = if ext == ".txt" {
            let n = to_text(&self.raw[..self.n], self.work);
            save_next(h, "Printer", "PRN_", ext, &self.work[..n])
        } else {
            let len = if ext == ".png" {
                let k = self.cur_page();
                printpage::png(self.paper, self.page_row(k), usize::from(self.info.len[k]), self.flags & F_CLEAN == 0, self.flags & F_MONO != 0, self.work)
            } else {
                pdf(self.paper, &self.info.len[..self.info.n], self.flags & F_MONO != 0, self.flags & F_CLEAN == 0, self.work)
            };
            save_next(h, "Printer", "PRN_", ext, &self.work[..len])
        };
        self.msg = result_text(S::PrnSaved, S::PrnFail, &r);
        if r.is_ok() {
            self.rescan(h);
        }
    }

    /// 보관함을 다시 읽고, 열어 둔 용지·고른 칸이 같은 번호를 가리키게 맞춘다 (새 파일이 끼면 칸이 밀려 다른 용지를 지우거나 저장할 수 있었음)
    fn rescan(&mut self, h: &mut dyn ToolHost) {
        let num = |s: &Self, k: usize| (k > 0 && k <= s.ns).then(|| s.saved[k - 1].num);
        let (open, sel) = (num(self, self.open), num(self, self.sel));
        self.scan(h);
        let at = |s: &Self, n: Option<u16>| n.and_then(|n| s.saved[..s.ns].iter().position(|v| v.num == n)).map_or(0, |i| i + 1);
        let to = at(self, open);
        if to == 0 && self.open != 0 {
            self.open_job(0, h);
        }
        self.open = to;
        self.sel = if sel.is_some() { at(self, sel) } else { self.sel.min(self.ns) };
    }

    /// 버리기: 고른 용지를 지움 (지금 용지면 인쇄 모음을 비움). 두 번 눌러야 함
    fn delete(&mut self, h: &mut dyn ToolHost) {
        let k = if self.box_focus { self.sel } else { self.open };
        if k > self.ns || (k > 0 && !h.can_remove()) || (k == 0 && self.cur_len() == 0) {
            return;
        }
        if !self.del_armed {
            self.del_armed = true;
            self.msg = Txt::from(tr(S::PvDelAgain));
            return;
        }
        self.del_armed = false;
        self.msg = Txt::new();
        if k == 0 {
            self.open_job(0, h);
            (self.n, self.cur_n, self.nfed, self.dropped, self.live) = (0, 0, 0, true, false);
            self.render();
            self.current = Peek::default();
            self.reveal = None;
            return;
        }
        let s = self.saved[k - 1];
        h.vol_select(0);
        for (has, ext) in [(s.prn, ".prn"), (s.txt, ".txt")] {
            if has {
                let _ = h.remove(job_name(s.num, ext).as_str());
            }
        }
        if self.open == k {
            self.open_job(0, h);
        }
        let sel = self.sel;
        self.rescan(h);
        self.sel = sel.min(self.ns);
    }

    fn cur_len(&self) -> usize {
        if self.open == 0 { self.n } else { self.cur_n }
    }

    pub fn dropped(&self) -> bool {
        self.dropped
    }

    /// 줄·쪽 넘기기, 초기화: 지금 용지에 이어 붙임
    fn feed(&mut self, b: &[u8], h: &mut dyn ToolHost) {
        self.open_job(0, h);
        if self.nfed + b.len() > self.fed.len() || self.n + b.len() > RAW_MAX / 2 {
            return;
        }
        self.fed[self.nfed..self.nfed + b.len()].copy_from_slice(b);
        self.nfed += b.len();
        self.raw[self.n..self.n + b.len()].copy_from_slice(b);
        self.n += b.len();
        self.render();
        self.reveal = None;
        self.follow = true;
    }

    /// 설정 줄 `i` 를 누름
    fn act(&mut self, i: usize, h: &mut dyn ToolHost) {
        match i {
            0 => {
                self.flags ^= F_INSTANT;
                self.start_printing();
            }
            1 => self.sound = !self.sound,
            2 => self.flags ^= F_STRIPE,
            3 => self.flags ^= F_MONO,
            5 | 6 => {
                self.flags ^= if i == 5 { F_JAMO } else { F_LONG };
                self.render();
                self.reveal = None;
            }
            7 => self.flags ^= F_CLEAN,
            8 => {
                if self.reveal.is_some() {
                    self.paused = !self.paused;
                } else {
                    self.start_printing();
                }
            }
            9 => self.feed(b"\r\n", h),
            10 => self.hex = !self.hex,
            11 => self.feed(b"\x1b@", h),
            _ => {}
        }
    }

    fn color(&self, v: u8) -> [u8; 3] {
        if self.flags & F_MONO != 0 { INK[0] } else { INK[usize::from(v - 1).min(INK.len() - 1)] }
    }

    /// 화면 종이 줄 `at` 의 인쇄 면 바탕색
    fn ground(&self, at: usize) -> [u8; 3] {
        if self.flags & F_STRIPE != 0 && (at / 36) % 2 == 1 { GREEN } else { PAPER }
    }

    /// 뜯는 줄(쪽 사이)이 화면 종이 줄 `a..b` 에 있는가
    fn tear(&self, a: usize, b: usize) -> bool {
        let mut y = TOP;
        (0..self.info.n.saturating_sub(1)).any(|k| {
            y += usize::from(self.info.len[k]);
            (a..b).contains(&y)
        })
    }

    /// 아직 안 찍힌 자리인가
    fn hidden(&self, x: usize, y: usize) -> bool {
        self.reveal.is_some_and(|(top, hx)| y >= top + BAND_ROWS || (y >= top && x >= hx))
    }

    /// 점 줄 `y..y+BAND_ROWS` 에 찍힌 가장 오른쪽 (없으면 0)
    fn band_end(&self, y: usize) -> usize {
        let end = (y + BAND_ROWS).min(self.inked.len());
        (y..end)
            .filter(|&r| self.inked[r])
            .filter_map(|r| self.paper[r * W / 2..][..W / 2].iter().rposition(|&b| b != 0))
            .map(|b| (b + 1) * 2)
            .max()
            .unwrap_or(0)
    }

    /// 탭 구멍 띠: 너비 `sp` 화소, 종이 쪽이 `inner`(오른쪽이면 참)
    #[allow(clippy::too_many_arguments)]
    fn strip(&self, c: &mut Canvas<'_>, x: u32, y: u32, sp: u32, h: u32, at0: usize, rpp: u32, right: bool) {
        if self.flags & F_CLEAN != 0 {
            rect(c, x, y, sp, h, PAPER);
            return;
        }
        rect(c, x, y, sp, h, BANDC);
        let r = (sp * 9 / STRIP as u32).max(2) as i64;
        let cx = i64::from(x + sp / 2);
        // 36 줄(0.5 inch)마다 구멍 하나
        let mut hole = at0 / 36 * 36 + 18;
        loop {
            let dy = (hole as i64 - at0 as i64) * 1000 / i64::from(rpp);
            if dy - r >= i64::from(h) {
                break;
            }
            for py in (dy - r).max(0)..(dy + r + 1).min(i64::from(h)) {
                let d = py - dy;
                let mut half = 0;
                while (half + 1) * (half + 1) + d * d <= r * r {
                    half += 1;
                }
                rect(c, (cx - half) as u32, y + py as u32, (2 * half + 1) as u32, 1, HOLE);
            }
            hole += 36;
        }
        // 접는 점선
        let lx = if right { x } else { x + sp - 1 };
        for py in (0..h).step_by(8) {
            rect(c, lx, y + py, 1, 4.min(h - py), CREASE);
        }
    }

    /// 종이를 화면 칸에 그린다. 화면 점 하나에 걸친 종이 점들의 색을 평균낸다
    fn paint(&mut self, c: &mut Canvas<'_>, ax: u32, ay: u32, aw: u32, ah: u32) {
        // 찍힌 너비에 맞춰 크게 (좁은 글은 크게, 80 자는 전부)
        let content = (self.used_w + 36).clamp(440, W);
        let z = [10, 14, 20][self.zoom as usize];
        // 점 하나의 화소 = num / den
        let (num, den) = (aw as usize * z, (content + 2 * STRIP) * 10);
        let sp = (STRIP * aw as usize / (content + 2 * STRIP)).max(8) as u32;
        let mid = aw.saturating_sub(2 * sp) as usize;
        // 종이 가로 120 dpi, 세로 72 dpi: 종이 줄 하나 = num*120 / (den*72) 화소
        let py_of = |row: usize| row * num * 120 / (den * 72);
        let row_of = |py: usize| py * den * 72 / (num * 120);
        self.vis = row_of(ah as usize).max(1);
        self.rows_per_px = (den as u64 * 72 * 1000 / (num as u64 * 120)) as u32;
        if let Some((y, _)) = self.reveal {
            self.top = (y + TOP + 60).saturating_sub(self.vis);
        } else if self.follow {
            self.top = (self.info.head + TOP + 24).saturating_sub(self.vis);
        }
        self.follow = false;
        self.scroll(self.top);
        let first = py_of(self.top);
        let rows = py_of(self.tall()).saturating_sub(first).min(ah as usize);
        rect(c, ax + sp, ay, mid as u32, ah, PAPER);
        self.strip(c, ax, ay, sp, ah, self.top, self.rows_per_px, false);
        self.strip(c, ax + aw - sp, ay, sp, ah, self.top, self.rows_per_px, true);
        let x0 = ax + sp;
        for oy in 0..ah as usize {
            let y = ay + oy as u32;
            let sy0 = row_of(first + oy);
            let sy1 = row_of(first + oy + 1).max(sy0 + 1);
            if self.flags & F_CLEAN == 0 && self.tear(sy0, sy1) {
                for x in (0..aw).step_by(12) {
                    rect(c, ax + x, y, 7.min(aw - x), 2.min(ay + ah - y), CREASE);
                }
                continue;
            }
            let ground = self.ground(sy0);
            let inked = oy < rows && (sy0..sy1).any(|at| at >= TOP && self.inked.get(at - TOP).copied().unwrap_or(false));
            if !inked {
                if ground != PAPER {
                    rect(c, x0, y, mid as u32, 1, ground);
                }
                continue;
            }
            let (mut run_x, mut run) = (0, None);
            for ox in 0..=mid {
                let col = (ox < mid).then(|| {
                    let sx0 = ox * den / num;
                    let sx1 = ((ox + 1) * den / num).max(sx0 + 1);
                    let mut sum = [0u32; 3];
                    let mut n = 0;
                    for at in sy0..sy1 {
                        for x in sx0..sx1 {
                            let dy = at.wrapping_sub(TOP);
                            let v = if x < W && at >= TOP && dy < self.info.height && !self.hidden(x, dy) {
                                printpage::dot(self.paper, x, dy)
                            } else {
                                0
                            };
                            let px = if v == 0 { ground } else { self.color(v) };
                            for (s, c) in sum.iter_mut().zip(px) {
                                *s += u32::from(c);
                            }
                            n += 1;
                        }
                    }
                    sum.map(|s| (s / n.max(1)) as u8)
                });
                if col != run {
                    if let Some(r) = run
                        && r != PAPER
                    {
                        rect(c, x0 + run_x as u32, y, (ox - run_x) as u32, 1, r);
                    }
                    run_x = ox;
                    run = col;
                }
            }
        }
        // 인쇄 머리: 지금 줄 아래 막대와 머리, 양옆 파란 세모
        if let Some((ry, hx)) = self.reveal {
            let gy = py_of(ry + TOP + BAND_ROWS);
            if gy >= first && gy < first + ah as usize {
                let y = ay + (gy - first) as u32;
                let bottom = ay + ah;
                rect(c, x0, y, mid as u32, 2.min(bottom - y), [0x8a, 0x90, 0xa8]);
                let hw = (sp * 2).clamp(40, 90);
                let hh = hw * 4 / 5;
                let px = x0 + ((hx * num / den) as u32).min((mid as u32).saturating_sub(hw));
                let top = y.saturating_sub(hh / 2).max(ay);
                let h = hh.min(bottom - top);
                status::rrect(c, px, top, hw, h, 6, [0x3a, 0x40, 0x56]);
                if h > hh / 2 {
                    rect(c, px + hw / 8, top + hh / 10, hw * 3 / 4, hh / 5, [0x1c, 0x20, 0x30]);
                    for k in 0..4u32 {
                        rect(c, px + hw / 8 + k * hw * 3 / 16, top + h - hh / 4, hw / 6, hh / 7, self.color([3, 7, 5, 4][k as usize]));
                    }
                }
                let t = (sp / 4).max(6);
                for d in 0..2 * t {
                    let w = t - d.abs_diff(t).min(t);
                    let ty = (y + d).saturating_sub(t);
                    if ty >= ay && ty < bottom {
                        rect(c, x0, ty, w, 1, BLUE);
                        rect(c, x0 + mid as u32 - w, ty, w, 1, BLUE);
                    }
                }
            }
        }
    }

    fn hit(&mut self, x: u32, y: u32, w: u32, h: u32, what: Hit) {
        if self.nhit < self.hits.len() {
            self.hits[self.nhit] = (x, y, w, h, what);
            self.nhit += 1;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn label(c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32, w: u32, h: u32, text: &str, color: [u8; 3]) {
        uifont::draw(c, Face::Regular, x, y, h, text, k.p(13), color, w);
    }

    /// 왼쪽: 뽑은 용지 보관함
    fn draw_box(&mut self, c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32, w: u32, h: u32) {
        let p = |v: u32| k.p(v);
        Self::label(c, k, x, y, w, p(20), tr(S::PvSheets), DIM);
        let (ch, step) = (p(134), p(142));
        let fit = (h.saturating_sub(p(24)) / step.max(1)).max(1) as usize;
        let total = self.ns + 1;
        let start = (self.sel + 1).saturating_sub(fit);
        for (row, i) in (start..total).take(fit).enumerate() {
            let cy = y + p(26) + row as u32 * step;
            if i == self.open || (i == self.sel && self.box_focus) {
                status::rrect(c, x, cy, w, ch, p(9), if i == self.sel && self.box_focus { WHITE } else { FOCUS });
            }
            status::rrect(c, x + 2, cy + 2, w - 4, ch - 4, p(8), PANEL);
            // 작은 종이 그림
            let (pw, ph) = (p(84), p(84));
            let (px, py) = (x + (w - pw) / 2, cy + p(8));
            rect(c, px, py, pw, ph, PAPER);
            let (num, peek) = if i == 0 { (0, self.current) } else { (self.saved[i - 1].num, self.saved[i - 1].peek) };
            for (l, &len) in peek.lines.iter().enumerate() {
                if len > 0 {
                    let lw = ((pw - p(14)) * u32::from(len) / 40).max(p(8));
                    rect(c, px + p(7), py + p(9) + l as u32 * p(10), lw, p(3).max(1), [0x6a, 0x6e, 0x80]);
                }
            }
            let mut name = Txt::<40>::new();
            let mut sub = Txt::<40>::new();
            if i == 0 {
                name.push(tr(S::PvCur));
                if self.reveal.is_some() {
                    sub.push(tr(S::PvPrinting)).push(" ");
                }
                if self.open == 0 {
                    sub.num(self.info.total as u64).push(tr(S::PvPage));
                }
            } else {
                name.push(peek.title());
                sub.push("#").num(u64::from(num)).push(if self.saved[i - 1].prn { "  PRN" } else { "  TXT" });
                if name.is_empty() {
                    name.push("PRN");
                }
            }
            let tw = w - p(12);
            let cx = |s: &str| x + (w - uifont::width(Face::Regular, s, p(13)).min(tw)) / 2;
            Self::label(c, k, cx(name.as_str()), cy + p(96), tw, p(17), name.as_str(), if i == self.open { FOCUS } else { WHITE });
            Self::label(c, k, cx(sub.as_str()), cy + p(113), tw, p(16), sub.as_str(), DIM);
            self.hit(x, cy, w, ch, Hit::Sheet(i as u8));
        }
    }

    /// 오른쪽: 설정
    fn draw_panel(&mut self, c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32, w: u32) {
        let p = |v: u32| k.p(v);
        let f = self.flags;
        let on = |b: bool| (tr(if b { S::PvOn } else { S::PvOff }), if b { GREENTX } else { DIM });
        let rows: [(&str, (&str, [u8; 3])); ROWS] = [
            (tr(S::PvAnim), (tr(if f & F_INSTANT == 0 { S::PvStep } else { S::PvNow }), DIM)),
            (tr(S::PvSound), on(self.sound)),
            (tr(S::PvPaperKind), (tr(if f & F_STRIPE != 0 { S::PvStripe } else { S::PvWhite }), DIM)),
            (tr(S::PvRibbon), (tr(if f & F_MONO != 0 { S::PvBlack } else { S::PvColor }), DIM)),
            (tr(S::PvChars), (tr(if self.korean { S::PvCharsKo } else { S::PvCharsMsx }), DIM)),
            (tr(S::PvHangul), on(self.korean && f & F_JAMO == 0)),
            (tr(S::PvLength), (tr(if f & F_LONG != 0 { S::PvIn12 } else { S::PvIn11 }), DIM)),
            (tr(S::PvHoles), on(f & F_CLEAN == 0)),
            (tr(S::PvPause), ("Space", DIM)),
            (tr(S::PvFeed), ("L · F", DIM)),
            (tr(S::PvHex), if self.hex { on(true) } else { ("H", DIM) }),
            (tr(S::PvReset), ("R", DIM)),
        ];
        // 묶음마다 두 칸씩
        let cw = (w - p(8)) / 2;
        let mut ry = y;
        let mut col = 0;
        for (i, (name, (value, vc))) in rows.into_iter().enumerate() {
            let head = match i {
                0 => Some(S::PvGroupView),
                4 => Some(S::PvGroupSet),
                8 => Some(S::PvGroupPaper),
                _ => None,
            };
            if let Some(s) = head {
                if col == 1 {
                    (col, ry) = (0, ry + p(50));
                }
                Self::label(c, k, x, ry, w, p(20), tr(s), DIM);
                ry += p(22);
            }
            let bx = x + col * (cw + p(8));
            let focus = i == self.row && !self.box_focus;
            status::rrect(c, bx, ry, cw, p(46), p(7), if focus { PANEL_ON } else { PANEL });
            if focus {
                rect(c, bx, ry + p(6), p(4), p(34), FOCUS);
            }
            Self::label(c, k, bx + p(12), ry + p(3), cw - p(16), p(20), name, if focus { FOCUS } else { WHITE });
            uifont::draw(c, Face::Regular, bx + p(12), ry + p(24), p(18), value, k.p(12), vc, cw - p(16));
            self.hit(bx, ry, cw, p(46), Hit::Row(i as u8));
            col += 1;
            if col == 2 {
                (col, ry) = (0, ry + p(50));
            }
        }
    }

    /// 아래: 저장·버리기 단추
    fn draw_buttons(&mut self, c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32) {
        let p = |v: u32| k.p(v);
        let mut bx = x;
        for (code, key, text, main) in [
            (0x1F, "S", S::PvBPdf, true),
            (0x22, "G", S::PvBPng, false),
            (0x14, "T", S::PvBTxt, false),
            (K_DEL, "Del", S::PvDel, false),
        ] {
            let text = tr(text);
            let kw = uifont::width(Face::Bold, key, p(12)) + p(16);
            let tw = uifont::width(Face::Bold, text, p(15));
            let bw = kw + tw + p(54);
            status::rrect(c, bx, y, bw, p(46), p(9), if main { FOCUS } else { PANEL });
            status::rrect(c, bx + p(14), y + p(12), kw, p(22), p(5), if main { [0xd9, 0x92, 0x1c] } else { DARK });
            uifont::draw(c, Face::Bold, bx + p(22), y + p(12), p(22), key, p(12), if main { DARKTX } else { DIM }, kw);
            uifont::draw(c, Face::Bold, bx + p(26) + kw, y, p(46), text, p(15), if main { DARKTX } else { WHITE }, tw + p(8));
            self.hit(bx, y, bw, p(46), Hit::Key(code));
            bx += bw + p(14);
        }
    }

    fn draw_hex(&mut self, c: &mut Canvas<'_>, k: &Scale, x: u32, y: u32, w: u32, h: u32) {
        let lh = k.p(20).max(1);
        rect(c, x, y, w, h, DARK);
        let fit = (h / lh) as usize;
        let lines = self.n.div_ceil(16);
        self.hex_top = self.hex_top.min(lines.saturating_sub(fit));
        for row in 0..fit.min(lines - self.hex_top) {
            let at = (self.hex_top + row) * 16;
            let mut t = Txt::<120>::new();
            let digit = |v: usize| &"0123456789ABCDEF"[v & 15..][..1];
            for s in [16, 12, 8, 4, 0] {
                t.push(digit(at >> s));
            }
            t.push("  ");
            let part = &self.raw[at..(at + 16).min(self.n)];
            for i in 0..16 {
                match part.get(i) {
                    Some(&b) => t.push(digit(usize::from(b >> 4))).push(digit(usize::from(b))).push(" "),
                    None => t.push("   "),
                };
            }
            t.push(" ");
            for &b in part {
                let ch = if (0x20..0x7F).contains(&b) { b } else { b'.' };
                t.push(core::str::from_utf8(core::slice::from_ref(&ch)).unwrap_or("."));
            }
            uifont::draw(c, Face::Mono, x + k.p(12), y + row as u32 * lh, lh, t.as_str(), k.p(12), WHITE, w);
        }
    }

    fn draw_new(&mut self, c: &mut Canvas<'_>) {
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let t = k.line();
        self.nhit = 0;
        let mut chip = Txt::<120>::new();
        if self.info.n > 0 {
            let cp = self.cur_page();
            chip.num((self.info.base + cp + 1) as u64).push(tr(S::PvPage));
            let line = self.info.head.saturating_sub(self.page_row(self.info.n - 1)) / 12 + 1;
            chip.push(" · ").num(line as u64).push(tr(S::PvLine));
        }
        let mut sub = Txt::<400>::new();
        if !self.msg.is_empty() {
            sub = self.msg;
        } else {
            if self.live && self.open == 0 {
                sub.push(tr(S::PvLive)).push(" · ");
            }
            sub.push(tr(S::PvModel)).push(" · ").push(tr(if self.flags & F_MONO != 0 { S::PvBlack } else { S::PvColor }));
        }
        let mut hs = [("", ""); 12];
        let n = keys(tr(S::PvKeys2), &mut hs);
        let fr = card(c, k, 1190, 840, tr(S::PvTitle), sub.as_str(), chip.as_str(), &hs[..n]);
        let gap = p(16);
        let (top, bottom) = (fr.body_y + t + p(12), fr.cmd_y);
        let (bw, rw) = (p(128), p(360));
        let btn_y = bottom.saturating_sub(p(58));
        let ph = btn_y.saturating_sub(top + p(14));
        self.draw_box(c, &k, fr.x + gap, top, bw, ph);
        // 오른쪽: 위에 지금 MSX 화면, 아래에 설정
        let rx = (fr.x + fr.w).saturating_sub(rw + gap);
        let sh = rw * 13 / 16;
        self.draw_monitor(c, &k, rx, top, rw, sh);
        self.draw_panel(c, &k, rx, top + sh + p(8), rw);
        let px = fr.x + gap + bw + gap;
        let pw = fr.w.saturating_sub(bw + rw + 4 * gap);
        // 종이 테두리
        status::rrect(c, px, top, pw, ph, p(10), DARK);
        let (ix, iy, iw, ih) = (px + p(24), top, pw.saturating_sub(p(48)), ph);
        if self.info.n == 0 {
            Self::label(c, &k, ix, iy + p(20), iw, p(22), tr(S::PrnNone), WHITE);
        } else if self.hex {
            self.draw_hex(c, &k, px + p(4), top + p(4), pw - p(8), ph - p(8));
        } else {
            self.paint(c, ix, iy, iw, ih);
            bar(c, k, px + pw - p(14), top + p(8), ph - p(16), self.top, self.vis, self.tall());
        }
        self.hit(ix, iy, iw, ih, Hit::Paper);
        self.draw_buttons(c, &k, fr.x + gap, btn_y);
        // 전체 화면 <-> 모니터 사이를 오가는 MSX 화면 (창 위에)
        if self.anim.is_some() {
            // 0 = 전체 화면, 1000 = 모니터 (끝에서 느려짐)
            let q = 1000 - self.anim_p.min(1000);
            let e = i64::from(1000 - q * q / 1000);
            let mix = |a: u32, b: u32| (i64::from(a) + (i64::from(b) - i64::from(a)) * e / 1000) as u32;
            let (f, m) = (self.full, self.mon);
            self.draw_screen(c, mix(f.0, m.0), mix(f.1, m.1), mix(f.2, m.2), mix(f.3, m.3));
        }
    }
}

impl ToolWin for PrnView<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::PRINTER
    }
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
        // 글꼴이 아직 없을 때: 작은 틀에 종이만
        let (x, y, w, h) = frame(c, f, sc, 700, 460, tr(S::PvTitle));
        let top = y + (f.height + 8) * sc;
        if self.info.n > 0 {
            self.paint(c, x + 8 * sc, top, w - 16 * sc, (y + h).saturating_sub(top + 8 * sc));
        }
        (x, y, w, h)
    }

    fn start(&mut self, h: &mut dyn ToolHost) -> Flow {
        self.scan(h);
        Flow::Stay
    }

    fn tick(&mut self, now_ms: u32) -> bool {
        if let Some((t0, closing)) = self.anim {
            let now = now_ms.max(1);
            let t0 = if t0 == 0 { now } else { t0 };
            self.anim = Some((t0, closing));
            let p = (now.wrapping_sub(t0).min(ANIM_MS) * 1000 / ANIM_MS).max(1);
            // 닫을 때는 거꾸로
            self.anim_p = if closing { 1000 - p } else { p };
            if p >= 1000 {
                self.anim = None;
                self.closed = closing;
            }
            return true;
        }
        let Some((mut y, mut x)) = self.reveal else { return false };
        if self.paused || self.hex {
            self.last_ms = 0;
            return false;
        }
        if self.last_ms == 0 {
            self.last_ms = now_ms.max(1);
            return false;
        }
        // 초당 10 번만 다시 그린다 (MSX 화면이 밀리지 않게)
        let dt = now_ms.wrapping_sub(self.last_ms);
        if dt < 100 {
            return false;
        }
        self.last_ms = now_ms.max(1);
        // 실물 속도: 초당 160 자 x 12 점
        let mut go = 192 * dt.min(300) as usize / 100;
        let stop = self.info.head + BAND_ROWS;
        while go > 0 && y < stop {
            let end = self.band_end(y);
            if x + go < end {
                x += go;
                break;
            }
            go = go.saturating_sub(end.saturating_sub(x).max(48));
            y += BAND_ROWS;
            x = 0;
        }
        self.reveal = (y < stop).then_some((y, x));
        if self.reveal.is_none() {
            self.follow = true;
        }
        true
    }

    fn screen_from(&mut self, x: u32, y: u32, w: u32, h: u32) {
        if w > 0 && h > 0 && self.screen_wh.0 > 0 {
            self.full = (x, y, w, h);
            (self.anim, self.anim_p) = (Some((0, false)), 0);
        }
    }

    fn wants_close(&self) -> bool {
        self.closed
    }

    fn result_bits(&self) -> Option<u8> {
        Some(self.flags | if self.sound { F_SOUND } else { 0 })
    }

    fn printer(&mut self, all: &[u8]) -> bool {
        self.take(all)
    }

    fn screen_buf(&mut self) -> Option<&mut [u8]> {
        Some(self.screen)
    }

    fn screen_ready(&mut self, w: u32, h: u32) -> bool {
        let len = ((w * 3 + 1) * h) as usize;
        if len > self.screen.len() {
            return false;
        }
        let sum = self.screen[..len]
            .as_chunks::<8>().0.iter()
            .fold(u64::from(w), |a, b| a.rotate_left(5) ^ u64::from_le_bytes(*b));
        let changed = sum != self.screen_sum;
        (self.screen_wh, self.screen_sum) = ((w, h), sum);
        changed
    }

    fn feed_bytes(&self) -> Option<(bool, &[u8])> {
        Some((self.dropped, self.fed()))
    }

    fn has_mouse(&self) -> bool {
        true
    }

    fn mouse(&mut self, m: &Ptr, h: &mut dyn ToolHost) -> Flow {
        if m.press & 2 != 0 {
            return self.close();
        }
        if m.wheel != 0 {
            self.reveal = None;
            let step = 24 * m.wheel.unsigned_abs() as usize;
            self.scroll(if m.wheel > 0 { self.top.saturating_sub(step) } else { self.top + step });
        }
        // 종이를 잡고 끌기
        if !m.held {
            self.drag = None;
        } else if let Some(last) = self.drag {
            let d = i64::from(m.y - last) * i64::from(self.rows_per_px) / 1000;
            if d != 0 {
                self.reveal = None;
                self.scroll((self.top as i64 - d).max(0) as usize);
                self.drag = Some(m.y);
            }
        }
        if m.press & 1 == 0 {
            return Flow::Stay;
        }
        let (px, py) = (m.x.max(0) as u32, m.y.max(0) as u32);
        let Some(what) = self.hits[..self.nhit]
            .iter()
            .find(|&&(x, y, w, hh, _)| (x..x + w).contains(&px) && (y..y + hh).contains(&py))
            .map(|h| h.4)
        else {
            return Flow::Stay;
        };
        match what {
            Hit::Row(i) => {
                (self.row, self.box_focus) = (usize::from(i), false);
                self.del_armed = false;
                self.msg = Txt::new();
                self.act(usize::from(i), h);
            }
            Hit::Sheet(i) => {
                (self.sel, self.box_focus) = (usize::from(i), false);
                self.del_armed = false;
                self.msg = Txt::new();
                self.open_job(usize::from(i), h);
            }
            Hit::Key(code) => return self.key(code, h),
            Hit::Paper => self.drag = Some(m.y),
        }
        Flow::Stay
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        if code != K_DEL {
            if self.del_armed {
                self.msg = Txt::new();
            }
            self.del_armed = false;
        }
        let paper_move = matches!(code, K_PGUP | K_PGDN | K_HOME | K_END);
        // 찍는 중에 종이를 움직이면 다 찍은 것으로
        if paper_move && self.reveal.take().is_some() {
            self.follow = true;
        }
        let page = (self.vis * 9 / 10).max(1);
        match code {
            K_ESC => return self.close(),
            K_TAB => {
                self.box_focus = !self.box_focus;
                self.sel = self.open;
            }
            K_UP if self.box_focus => self.sel = self.sel.saturating_sub(1),
            K_DOWN if self.box_focus => self.sel = (self.sel + 1).min(self.ns),
            K_UP => self.row = (self.row + ROWS - 1) % ROWS,
            K_DOWN => self.row = (self.row + 1) % ROWS,
            K_ENTER if self.box_focus => {
                self.open_job(self.sel, h);
                self.box_focus = false;
            }
            K_ENTER | K_LEFT | K_RIGHT if !self.box_focus => self.act(self.row, h),
            K_PGUP if self.hex => self.hex_top = self.hex_top.saturating_sub(24),
            K_PGDN if self.hex => self.hex_top += 24,
            K_PGUP => self.scroll(self.top.saturating_sub(page)),
            K_PGDN => self.scroll(self.top + page),
            K_HOME => (self.top, self.hex_top) = (0, 0),
            K_END => {
                self.scroll(usize::MAX);
                self.hex_top = usize::MAX;
            }
            // + (= 키·숫자판 +) / - 로 넓혀 보기
            0x0D | 0x4E => self.zoom = (self.zoom + 1).min(2),
            0x0C | 0x4A => self.zoom = self.zoom.saturating_sub(1),
            K_SPACE => self.act(8, h),
            0x26 => self.feed(b"\r\n", h),
            0x21 => self.feed(b"\x0c", h),
            0x23 => self.act(10, h),
            0x13 => self.act(11, h),
            0x1F => self.save(h, ".pdf"),
            0x22 => self.save(h, ".png"),
            0x14 => self.save(h, ".txt"),
            K_DEL => self.delete(h),
            _ => {}
        }
        Flow::Stay
    }
}


// made in Kim.T.W. 수정일 : 2026-12-04
//! 이미지 만들기 (UI-2, 9.0.23 `fe_sys.inc` 의 `open_image_dialog`·`img_*` · `dskimg.c` — 빠진기능표 U-8).
//!
//! 빈 디스크 이미지(.dsk, 형식 9가지)와 하드 디스크 이미지(.hdd: Nextor FAT16 · MSX-DOS2 FAT12+FAT16 · 빈 디스크, 파티션 1~4개)를 새 파일로 만든다.
//! 이미지 바이트는 `msx_core::dskimg`(9.0.23 `dskimg.c` 이식, C 와 바이트까지 같음)가 만들고 USB 에 [`ToolHost::write_all`] 로 쓴다.
//! 같은 이름이 이미 있으면 만들지 않는다. 쓰기가 안 되면 이유를 알린다.
//! **한계**: 하드 이미지는 통째로 메모리에 만들어 한 번에 쓰므로 작업 버퍼 크기까지만 만든다(큰 하드 이미지는 USB 쪽 이어 쓰기가 생긴 뒤).
//! "만든 뒤 드라이브에 넣기"는 이 창에 없다(만든 파일은 F9 로 넣는다).
//!
//! 키: ↑/↓ 항목 · ←/→ 값 · 글자(이름 칸) · Backspace · Enter 만들기·폴더 고르기 · Esc 닫기.

use crate::font::Font;
use crate::lang::{S, tr};
use crate::menu::{self, Listing};
use crate::overlay::{Canvas, HELP, NOTE, SEL_BG, SEL_TEXT, TEXT};
use crate::toolwin::*;
use msx_core::dskimg::*;

const R_KIND: usize = 0;
const R_FMT: usize = 1;
const R_PARTS: usize = 2;
const R_SIZE: usize = 3;
const R_NAME: usize = 4;
const R_DIR: usize = 5;
const R_GO: usize = 6;
const ROWS: usize = 7;

/// 하나의 이미지 파일을 쓸 때 이 길의 한도(MB) — 작업 버퍼가 이보다 작으면 그만큼
fn limit_mb(buf_len: usize) -> u32 {
    (buf_len >> 20) as u32
}

/// 이미지 만들기 창
pub struct ImgMake<'a> {
    buf: &'a mut [u8],
    sel: usize,
    /// 0 = 디스크, 1 = 하드 디스크
    kind: u8,
    fmt: usize,
    hdk: u8,
    nparts: u32,
    mb: u32,
    name: TextIn<8>,
    /// 저장 폴더 (USB 경로, 빈 글 = 루트)
    dir: Txt<96>,
    /// 폴더 고르는 중
    picking: Option<Picker>,
    msg: Txt<160>,
    err: bool,
    /// 마지막으로 만든 파일 경로 (셸이 "넣기" 따위에 쓸 수 있게)
    pub made: Option<Txt<{ io_svc::PATH_MAX }>>,
}

struct Picker {
    path: Txt<96>,
    list: Listing,
    sel: usize,
}

impl<'a> ImgMake<'a> {
    /// `buf` = 이미지를 만들 작업 버퍼(크기 = 만들 수 있는 이미지의 한도)
    pub fn new(buf: &'a mut [u8]) -> Self {
        let mut w = Self {
            buf,
            sel: 0,
            kind: 0,
            fmt: 0,
            hdk: HDI_NEXTOR_FAT16,
            nparts: 1,
            mb: 16,
            name: TextIn::new("NEWDISK"),
            dir: Txt::new(),
            picking: None,
            msg: Txt::new(),
            err: false,
            made: None,
        };
        w.fix_size();
        w
    }

    fn lim(&self) -> u32 {
        limit_mb(self.buf.len())
    }

    /// 이 종류에 쓸 수 있는 크기 목록(MB, 버퍼 한도 안)
    fn sizes(&self, out: &mut [u32; 16]) -> usize {
        let mut n = 0;
        for &mb in &HD_SIZES_MB {
            let mb = u32::from(mb);
            let ok = hd_size_ok(self.hdk, mb)
                && hd_parts_ok(self.hdk, self.nparts, mb, HD_TOTAL_LIMIT_DEFAULT)
                && hd_total_mb(self.hdk, self.nparts, mb) <= u64::from(self.lim());
            if ok && n < out.len() {
                out[n] = mb;
                n += 1;
            }
        }
        n
    }

    fn multi(&self) -> bool {
        self.kind == 1 && (self.hdk == HDI_NEXTOR_FAT16 || self.hdk == HDI_DOS2_FAT12)
    }

    fn fix_size(&mut self) {
        if !self.multi() {
            self.nparts = 1;
        }
        let mut l = [0u32; 16];
        let n = self.sizes(&mut l);
        if n > 0 && !l[..n].contains(&self.mb) {
            self.mb = l[..n].iter().copied().rfind(|&m| m <= 16).unwrap_or(l[0]);
        }
    }

    fn rows(&self, out: &mut [usize; ROWS]) -> usize {
        let mut n = 0;
        out[n] = R_KIND;
        n += 1;
        out[n] = R_FMT;
        n += 1;
        if self.multi() {
            out[n] = R_PARTS;
            n += 1;
        }
        if self.kind == 1 {
            out[n] = R_SIZE;
            n += 1;
        }
        for r in [R_NAME, R_DIR, R_GO] {
            out[n] = r;
            n += 1;
        }
        n
    }

    fn row_label(r: usize) -> S {
        match r {
            R_KIND => S::ImgKind,
            R_FMT => S::ImgFmt,
            R_PARTS => S::ImgParts,
            R_SIZE => S::ImgSize,
            R_NAME => S::ImgName,
            R_DIR => S::ImgDir,
            _ => S::ImgMake,
        }
    }

    fn value(&self, r: usize) -> Txt<120> {
        let mut t = Txt::new();
        match r {
            R_KIND => {
                t.push(tr(if self.kind == 1 { S::ImgHd } else { S::ImgDisk }));
            }
            R_FMT => {
                if self.kind == 1 {
                    t.push(tr(match self.hdk {
                        HDI_NEXTOR_FAT16 => S::ImgHdkNextor,
                        HDI_DOS2_FAT12 => S::ImgHdkDos2,
                        _ => S::ImgHdkBlank,
                    }));
                } else {
                    t.push(DSK_TABLE[self.fmt].name);
                }
            }
            R_PARTS => {
                t.num(u64::from(self.nparts));
            }
            R_SIZE => {
                t.num(u64::from(self.mb)).push(" MB");
                if self.nparts > 1 {
                    t.push("  (")
                        .num(hd_total_mb(self.hdk, self.nparts, self.mb))
                        .push(" MB)");
                }
            }
            R_NAME => {
                t.push(self.name.as_str())
                    .push(if self.sel_is(R_NAME) { "_" } else { "" })
                    .push(if self.kind == 1 { ".hdd" } else { ".dsk" });
            }
            R_DIR => {
                t.push("USB /").push(self.dir.as_str());
            }
            _ => {}
        }
        t
    }

    fn sel_is(&self, r: usize) -> bool {
        let mut rows = [0usize; ROWS];
        let n = self.rows(&mut rows);
        rows[..n].get(self.sel).copied() == Some(r)
    }

    fn cur_row(&self) -> usize {
        let mut rows = [0usize; ROWS];
        let n = self.rows(&mut rows);
        rows[self.sel.min(n - 1)]
    }

    fn step(&mut self, r: usize, dir: i32) {
        match r {
            R_KIND => {
                self.kind ^= 1;
                self.fix_size();
            }
            R_FMT => {
                if self.kind == 1 {
                    self.hdk = ((i32::from(self.hdk) + dir).rem_euclid(i32::from(HDI_KINDS))) as u8;
                } else {
                    self.fmt = ((self.fmt as i32 + dir).rem_euclid(DSK_FORMATS as i32)) as usize;
                }
                self.fix_size();
            }
            R_PARTS => {
                self.nparts =
                    ((self.nparts as i32 - 1 + dir).rem_euclid(HD_MAX_PARTS as i32) + 1) as u32;
                self.fix_size();
            }
            R_SIZE => {
                let mut l = [0u32; 16];
                let n = self.sizes(&mut l);
                if n > 0 {
                    let i = l[..n].iter().position(|&m| m == self.mb).unwrap_or(0) as i32;
                    self.mb = l[(i + dir).rem_euclid(n as i32) as usize];
                }
            }
            _ => {}
        }
    }

    fn say2(&mut self, a: S, b: &str, err: bool) {
        let mut t = Txt::<160>::new();
        t.push(tr(a));
        if !b.is_empty() {
            t.push(": ").push(b);
        }
        self.msg = t;
        self.err = err;
    }

    /// 만들기
    fn make(&mut self, h: &mut dyn ToolHost) {
        let mut ext_name = Txt::<24>::new();
        let nm = if self.name.as_str().is_empty() {
            "NEWDISK"
        } else {
            self.name.as_str()
        };
        ext_name
            .push(nm)
            .push(if self.kind == 1 { ".hdd" } else { ".dsk" });
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(n) = menu::join(self.dir.as_str(), ext_name.as_str(), &mut pb) else {
            self.say2(S::ImgFail, "", true);
            return;
        };
        let Ok(path) = core::str::from_utf8(&pb[..n]) else {
            return;
        };
        if h.size(path).is_some() {
            self.say2(S::ImgExists, ext_name.as_str(), true);
            return;
        }
        if !h.can_write() {
            self.say2(S::FmReadonly, "", true);
            return;
        }
        // 이미지 만들기
        let total = if self.kind == 0 {
            let n = dsk_build(self.fmt, self.buf, nm);
            if n == 0 {
                self.say2(S::ImgFail, "", true);
                return;
            }
            n
        } else {
            let tot_mb = hd_total_mb(self.hdk, self.nparts, self.mb);
            let total = (tot_mb as usize) << 20;
            if tot_mb > u64::from(self.lim()) || total > self.buf.len() {
                self.say2(S::ImgTooBig, "", true);
                return;
            }
            self.buf[..total].fill(0);
            let (hdk, np, mb) = (self.hdk, self.nparts, self.mb);
            // 앞부분들을 이미지 안 제자리에 쓴다 (idx 0 = MBR + 첫 파티션)
            for idx in (0..np).rev() {
                let (len, at) = hd_build_part(
                    hdk,
                    np,
                    idx,
                    mb,
                    HD_TOTAL_LIMIT_DEFAULT,
                    &mut self.buf[..],
                    nm,
                );
                if len == 0 {
                    self.say2(S::ImgFail, "", true);
                    return;
                }
                // 뒤 파티션부터 만들어 이미지 안 제자리로 옮긴다 (맨 앞 파티션은 마지막에 그대로)
                if at != 0 {
                    let dst = at as usize * 512;
                    if dst + len > self.buf.len() {
                        self.say2(S::ImgFail, "", true);
                        return;
                    }
                    self.buf.copy_within(0..len, dst);
                    self.buf[..len].fill(0);
                }
            }
            total
        };
        match h.write_all(path, &self.buf[..total]) {
            HostRes::Ok => {
                self.made = Some(Txt::from(path));
                let mut t = Txt::<160>::new();
                t.push(tr(S::ImgDone)).push(": ").push(path);
                self.msg = t;
                self.err = false;
            }
            HostRes::NoSpace => self.say2(S::ImgNospace, "", true),
            HostRes::ReadOnly => self.say2(S::FmReadonly, "", true),
            _ => self.say2(S::ImgFail, "", true),
        }
    }

    fn pick_key(&mut self, code: u8, h: &mut dyn ToolHost) {
        let Some(p) = self.picking.as_mut() else {
            return;
        };
        // 줄 0 = "여기에 저장", 1.. = 폴더
        let dirs = |l: &Listing| (0..l.len()).filter(|&i| l.item(i).dir).count();
        let n = 1 + dirs(&p.list);
        match code {
            K_ESC => self.picking = None,
            K_UP => p.sel = p.sel.saturating_sub(1),
            K_DOWN => p.sel = (p.sel + 1).min(n - 1),
            K_BACK | K_LEFT => {
                let par = menu::parent_dir(p.path.as_str());
                p.path = Txt::from(par);
                p.sel = 0;
                let ok = h.list(p.path.as_str(), &mut p.list);
                let _ = ok;
            }
            K_ENTER | K_RIGHT => {
                if p.sel == 0 {
                    self.dir = p.path;
                    self.picking = None;
                    return;
                }
                let mut k = 0;
                let mut name = Txt::<64>::new();
                for i in 0..p.list.len() {
                    if p.list.item(i).dir {
                        k += 1;
                        if k == p.sel {
                            name.push(p.list.name(i));
                        }
                    }
                }
                let mut b = [0u8; io_svc::PATH_MAX];
                if let Some(n) = menu::join(p.path.as_str(), name.as_str(), &mut b)
                    && let Ok(s) = core::str::from_utf8(&b[..n])
                {
                    p.path = Txt::from(s);
                    p.sel = 0;
                    h.list(p.path.as_str(), &mut p.list);
                }
            }
            _ => {}
        }
    }
}

/// 새 모양 (시안 `ImageMake.dc.html`)
impl ImgMake<'_> {
    fn draw_new(&self, c: &mut Canvas<'_>) {
        use crate::browse_ui::{
            ACC, BADTXT, FOLDER, ICON_FOLDER, MUTED, OK, ON_ACC, Scale, TEXT as FG, bar, icon,
        };
        use crate::status::rrect;
        use crate::ui_edit::{VALUE, frame_keys, para, segments, sel_row, status_line};
        use crate::uifont::{self, Face};
        let k = Scale::of(c.w, c.h);
        let p = |v: u32| k.p(v);
        let wu = 720;
        if let Some(pk) = &self.picking {
            let fr = frame_keys(
                c,
                k,
                wu,
                600,
                tr(S::ImgTitle),
                tr(S::ImgDir),
                "",
                tr(S::ImgPickKeys),
            );
            let (x, w) = (fr.x + p(13), fr.w.saturating_sub(p(26)));
            let mut path = Txt::<140>::new();
            path.push("USB /").push(pk.path.as_str());
            status_line(c, k, x, fr.body_y + p(12), w, path.as_str(), FG);
            let y = fr.body_y + p(54);
            let rh = p(38).max(1);
            let vis = (fr.cmd_y.saturating_sub(y + p(8)) / rh).max(1) as usize;
            let n = 1 + (0..pk.list.len()).filter(|&i| pk.list.item(i).dir).count();
            let top = pk.sel.saturating_sub(vis - 1);
            let mut dirs = (0..pk.list.len())
                .filter(|&i| pk.list.item(i).dir)
                .skip(top.saturating_sub(1));
            for v in 0..vis.min(n.saturating_sub(top)) {
                let r = top + v;
                let ry = y + v as u32 * rh;
                let on = r == pk.sel;
                if on {
                    sel_row(c, k, x, ry, w, rh);
                }
                let name = if r == 0 {
                    tr(S::ImgHere)
                } else {
                    dirs.next().map_or("", |i| pk.list.name(i))
                };
                if r > 0 {
                    icon(
                        c,
                        x + p(14),
                        ry + (rh - p(17)) / 2,
                        p(17),
                        &ICON_FOLDER,
                        FOLDER,
                    );
                }
                uifont::draw(
                    c,
                    if on { Face::Semi } else { Face::Regular },
                    x + p(41),
                    ry,
                    rh,
                    name,
                    p(14),
                    if on { ACC } else { FG },
                    w.saturating_sub(p(60)),
                );
            }
            bar(c, k, fr.x + fr.w - p(9), y, vis as u32 * rh, top, vis, n);
            return;
        }
        let mut rows = [0usize; ROWS];
        let n = self.rows(&mut rows);
        let (lw, lh) = (p(wu - 56).max(1), p(20).max(1));
        let units = |px: u32| (u64::from(px) * 800 / u64::from(p(800).max(1))) as u32;
        let note_h = units(para(None, 0, 0, lh, tr(S::ImgNote), p(12), lw, MUTED) * lh);
        let msg_h = if self.msg.is_empty() { 0 } else { 40 };
        let fr = frame_keys(
            c,
            k,
            wu,
            2 + 65 + 12 + n as u32 * 46 + 10 + note_h + 10 + msg_h + 12 + 42,
            tr(S::ImgTitle),
            tr(S::ImgSub),
            "",
            tr(S::ImgKeys),
        );
        let (x, w) = (fr.x + p(13), fr.w.saturating_sub(p(26)));
        let right = x + w - p(12);
        let mut y = fr.body_y + p(12);
        let rh = p(46);
        let cur = self.sel.min(n - 1);
        for (i, &r) in rows[..n].iter().enumerate() {
            let on = i == cur;
            if on {
                sel_row(c, k, x, y, w, rh);
            }
            if r == R_GO {
                // 만들기 단추 (오른쪽)
                let label = tr(S::ImgMake);
                let kw = uifont::width(Face::Mono, "Enter", p(11)) + p(12);
                let bw = p(22) * 2 + kw + p(8) + uifont::width(Face::Bold, label, p(14));
                let (bx, by, bh) = (right.saturating_sub(bw), y + p(4), p(38));
                rrect(c, bx, by, bw, bh, p(10), ACC);
                rrect(
                    c,
                    bx + p(22),
                    by + p(10),
                    kw,
                    p(18),
                    p(5),
                    [0xda, 0x97, 0x27],
                );
                uifont::draw(
                    c,
                    Face::Mono,
                    bx + p(28),
                    by + p(10),
                    p(18),
                    "Enter",
                    p(11),
                    ON_ACC,
                    kw,
                );
                uifont::draw(
                    c,
                    Face::Bold,
                    bx + p(30) + kw,
                    by,
                    bh,
                    label,
                    p(14),
                    ON_ACC,
                    bw,
                );
                y += rh;
                continue;
            }
            let label = tr(Self::row_label(r));
            let face = if on { Face::Semi } else { Face::Regular };
            let lab_w = uifont::draw(
                c,
                face,
                x + p(16),
                y,
                rh,
                label,
                p(14),
                if on { ACC } else { FG },
                w / 3,
            );
            let vmax = w.saturating_sub(lab_w + p(48));
            match r {
                R_KIND => {
                    // 종류 글에서 확장자 괄호는 폭이 모자라면 뗀다
                    let (a, b) = (tr(S::ImgDisk), tr(S::ImgHd));
                    let cut = |s: &'static str| s.split_once(" (").map_or(s, |v| v.0);
                    let full = uifont::width(Face::Bold, a, p(12))
                        + uifont::width(Face::Bold, b, p(12))
                        + p(56)
                        <= vmax;
                    let items = if full { [a, b] } else { [cut(a), cut(b)] };
                    segments(c, k, right, y, rh, &items, usize::from(self.kind));
                }
                R_PARTS => {
                    const NUMS: [&str; 8] = ["1", "2", "3", "4", "5", "6", "7", "8"];
                    let m = (HD_MAX_PARTS as usize).min(NUMS.len());
                    segments(
                        c,
                        k,
                        right,
                        y,
                        rh,
                        &NUMS[..m],
                        (self.nparts as usize).saturating_sub(1),
                    );
                }
                R_SIZE => {
                    let v = self.value(r);
                    let vw = uifont::width(Face::Mono, v.as_str(), p(13)).max(p(60));
                    uifont::draw(
                        c,
                        Face::Mono,
                        right.saturating_sub(uifont::width(Face::Mono, v.as_str(), p(13))),
                        y,
                        rh,
                        v.as_str(),
                        p(13),
                        FG,
                        vw,
                    );
                    let sw = p(226);
                    let sx = right.saturating_sub(vw + p(14) + sw);
                    let mut l = [0u32; 16];
                    let ns = self.sizes(&mut l);
                    let at = l[..ns].iter().position(|&m| m == self.mb).unwrap_or(0) as u32;
                    let fill = if ns > 1 { sw * at / (ns as u32 - 1) } else { 0 };
                    rrect(
                        c,
                        sx,
                        y + rh / 2 - p(2),
                        sw,
                        p(5),
                        p(2),
                        crate::browse_ui::CHIP,
                    );
                    rrect(c, sx, y + rh / 2 - p(2), fill.max(p(5)), p(5), p(2), ACC);
                    rrect(
                        c,
                        (sx + fill).saturating_sub(p(8)),
                        y + rh / 2 - p(8),
                        p(16),
                        p(16),
                        p(8),
                        FG,
                    );
                }
                _ => {
                    let mut v = self.value(r);
                    if r == R_DIR {
                        v.push("  ›");
                    }
                    let vw = uifont::width(Face::Mono, v.as_str(), p(13)).min(vmax);
                    uifont::draw(
                        c,
                        Face::Mono,
                        right.saturating_sub(vw),
                        y,
                        rh,
                        v.as_str(),
                        p(13),
                        VALUE,
                        vw,
                    );
                }
            }
            y += rh;
        }
        y += p(10);
        y += para(Some(c), x + p(16), y, lh, tr(S::ImgNote), p(12), lw, MUTED) * lh + p(10);
        if !self.msg.is_empty() {
            status_line(
                c,
                k,
                x,
                y,
                w,
                self.msg.as_str(),
                if self.err { BADTXT } else { OK },
            );
        }
    }
}

impl ToolWin for ImgMake<'_> {
    fn help_topic(&self) -> u8 {
        crate::scrhelp::IMAGE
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
        let (x, y, w, h) = frame(c, f, sc, 760, 400, tr(S::ImgTitle));
        let pad = 14 * sc;
        let inner = w / sc - 28;
        if let Some(p) = &self.picking {
            let mut head = Txt::<140>::new();
            head.push(tr(S::ImgDir))
                .push(": USB /")
                .push(p.path.as_str());
            c.text_s(
                f,
                x + pad,
                y + (f.height + 8) * sc,
                crate::overlay::fit(f, head.as_str(), inner),
                TEXT,
                None,
                sc,
            );
            let mut ly = y + (2 * f.height + 14) * sc;
            let vis = ((h / sc).saturating_sub(2 * f.height + 40) / f.height).max(1) as usize;
            let n = 1 + (0..p.list.len()).filter(|&i| p.list.item(i).dir).count();
            let top = p.sel.saturating_sub(vis - 1);
            let mut k = 0usize;
            for r in 0..n {
                let name = if r == 0 {
                    tr(S::ImgHere)
                } else {
                    // r 번째 폴더
                    let mut kk = 0;
                    let mut nm = "";
                    for i in 0..p.list.len() {
                        if p.list.item(i).dir {
                            kk += 1;
                            if kk == r {
                                nm = p.list.name(i);
                            }
                        }
                    }
                    nm
                };
                if r >= top && k < vis {
                    row(
                        c,
                        f,
                        sc,
                        x + pad,
                        ly,
                        w - 2 * pad,
                        r == p.sel,
                        name,
                        if r == 0 { "" } else { "<DIR>" },
                        TEXT,
                    );
                    ly += f.height * sc;
                    k += 1;
                }
            }
            wrapped(
                c,
                f,
                sc,
                x + pad,
                y + h - (2 * f.height + 6) * sc,
                inner,
                tr(S::ImgPickKeys),
                HELP,
            );
            return (x, y, w, h);
        }
        c.text_s(
            f,
            x + pad,
            y + (f.height + 8) * sc,
            tr(S::ImgSub),
            HELP,
            None,
            sc,
        );
        let mut rows = [0usize; ROWS];
        let n = self.rows(&mut rows);
        let lw = 150u32;
        let mut ly = y + (2 * f.height + 18) * sc;
        for (i, &r) in rows[..n].iter().enumerate() {
            let on = i == self.sel.min(n - 1);
            if on {
                c.fill_rect(x + 6 * sc, ly, w - 12 * sc, f.height * sc, SEL_BG);
            }
            let col = if on { SEL_TEXT } else { TEXT };
            if r == R_GO {
                c.text_s(f, x + pad, ly, tr(S::ImgMake), col, None, sc);
            } else {
                c.text_s(f, x + pad, ly, tr(Self::row_label(r)), col, None, sc);
                let v = self.value(r);
                c.text_s(
                    f,
                    x + (pad / sc + lw) * sc,
                    ly,
                    crate::overlay::fit(f, v.as_str(), inner.saturating_sub(lw)),
                    col,
                    None,
                    sc,
                );
            }
            ly += (f.height + 4) * sc;
        }
        ly += 6 * sc;
        if !self.msg.is_empty() {
            c.text_s(
                f,
                x + pad,
                ly,
                crate::overlay::fit(f, self.msg.as_str(), inner),
                if self.err { ERR_COL } else { NOTE },
                None,
                sc,
            );
        }
        let ny = y + h - (4 * f.height + 8) * sc;
        let lines = wrapped(c, f, sc, x + pad, ny, inner, tr(S::ImgNote), HELP);
        wrapped(
            c,
            f,
            sc,
            x + pad,
            ny + (lines * f.height + 4) * sc,
            inner,
            tr(S::ImgKeys),
            HELP,
        );
        (x, y, w, h)
    }

    fn key(&mut self, code: u8, h: &mut dyn ToolHost) -> Flow {
        let code = nav(code);
        if self.picking.is_some() {
            self.pick_key(code, h);
            return Flow::Stay;
        }
        let r = self.cur_row();
        let mut rows = [0usize; ROWS];
        let n = self.rows(&mut rows);
        match code {
            K_ESC => return Flow::Close,
            K_UP => self.sel = (self.sel + n - 1) % n,
            K_DOWN => self.sel = (self.sel + 1) % n,
            K_LEFT => self.step(r, -1),
            K_RIGHT => self.step(r, 1),
            K_ENTER => match r {
                R_GO => self.make(h),
                R_DIR => {
                    let mut p = Picker {
                        path: self.dir,
                        list: Listing::new(),
                        sel: 0,
                    };
                    if !h.list(p.path.as_str(), &mut p.list) {
                        self.say2(S::DcReadfail, "", true);
                    } else {
                        self.picking = Some(p);
                    }
                }
                R_KIND | R_FMT | R_PARTS | R_SIZE => self.step(r, 1),
                _ => {}
            },
            _ if r == R_NAME => {
                self.name.lower = false;
                let _ = self.name.key(code);
            }
            _ => {}
        }
        if self.sel >= {
            let mut rr = [0usize; ROWS];
            self.rows(&mut rr)
        } {
            self.sel = 0;
        }
        if code != K_ENTER {
            self.msg.clear();
        }
        Flow::Stay
    }
}


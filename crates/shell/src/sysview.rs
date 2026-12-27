// made in Kim.T.W. 수정일 : 2026-12-25
//! 시스템 보기 — 9.0.23 `fe_sysview.inc`·`fe_sysperf.inc`: 화면 가득한 카드, 탭 "1 성능 · 2 배치".
//! 성능: 왼쪽 CPU·메모리·디스크 작은 그래프 목록, 오른쪽 선택한 항목의 최근 60 초 그래프(코어 칸)·범례·수치 넷.
//! 배치: 책상 위 지금 꽂힌 주변기기(모니터·본체·카트리지·디스크·카세트·MIDI) 그림.
//! 순수 그리기(호스트 시험). 값은 부르는 쪽이 [`PerfIn`]·[`DeskIn`] 으로 채운다 — R 에서 잴 수 있는 것(본체 코어 사용률 기록·CPU 이름·기준 속도·MSX 속도)만 보이고,
//! 못 재는 것(코어별 일부)은 "안 씀" 칸으로 둔다. 디스크 = USB 파일 접근 활성 시간(`io_boot::iostat`).

use crate::browse_ui::TEXT as INK;
use crate::browse_ui::{
    ACC, BADTXT, BLUE, CHIP as NCHIP, DARK, FAINT, Frame, LINE, MUTED, OK, ON_ACC, Scale, ZEBRA,
    boxed, frame, rect,
};
use crate::font::Font;
use crate::lang;
use crate::overlay::Canvas;
use crate::status::{self, col};
use crate::ui::{ACC2, CHIP, FIELD, ROWSEL, Ui, WHITE, rgb};
use crate::uifont::{self, Face};

/// 지금 상태
#[derive(Clone, Copy, Debug, Default)]
pub struct SysView {
    /// 0 성능, 1 배치
    pub tab: u8,
    /// 성능 쪽에서 고른 항목 0 CPU · 1 메모리 · 2 디스크
    pub sel: usize,
}

/// 성능 쪽 값
#[derive(Clone, Copy, Debug)]
pub struct PerfIn<'a> {
    pub cpu_name: &'a str,
    pub tsc_hz: u64,
    /// 본체 코어 사용률 % 의 최근 기록 (오래된 것부터), `n` = 채운 칸
    pub hist: &'a [u8],
    pub n: usize,
    /// MSX 속도 %
    pub speed: u32,
    /// 일꾼 코어(0 부터)마다 사용률 % 의 최근 기록 (오래된 것부터, 같은 길이 [`HIST_N`]) — 쓰는 코어 수만큼, 나머지는 `None`
    pub workers: &'a [Option<&'a [u8]>],
    /// PC 전체 코어 수 (모르면 0)
    pub logical: u32,
    /// 메모리 (전체, 남음) 바이트 — 모르면 `None`
    pub mem: Option<(u64, u64)>,
    /// 메모리 사용률 % 의 최근 기록 (오래된 것부터), `mem_n` = 채운 칸
    pub mem_hist: &'a [u8],
    pub mem_n: usize,
    /// 디스크(USB 파일 접근) 쪽 값 — 활성 시간 % 의 최근 기록과 채운 칸, 지난 1 초의 읽기·쓰기 횟수, 최근 접근 기록 (오래된 것부터)
    pub io_hist: &'a [u8],
    pub io_n: usize,
    pub io_r: u32,
    pub io_w: u32,
    pub io_rows: &'a [IoRow],
    /// CPU 온도(℃) — 읽을 수 없는 CPU 면 `None`
    pub temp_c: Option<i32>,
}

/// 디스크 > 최근 접근 한 줄 (9.0.23 `io_ring`): 시각(초)·구분·걸린 시간(ms)·경로 끝
#[derive(Clone, Copy, Debug)]
pub struct IoRow {
    pub at_s: u32,
    pub write: bool,
    pub ms: u32,
    pub path: [u8; 40],
    pub plen: u8,
}

/// 이 시간(ms) 이상 걸린 접근은 빨강 — 소리 버퍼(47 ms)보다 길다
const IO_SLOW_MS: u32 = 47;

/// 배치 쪽 값: 기종 이름과 꽂힌 장치 (이름, 값) 줄
#[derive(Clone, Copy, Debug)]
pub struct DeskIn<'a> {
    pub machine: &'a str,
    pub items: &'a [(&'a str, &'a str)],
    pub midi: Option<&'a str>,
}

fn ko() -> bool {
    lang::get() == 0
}

/// 한국어면 `a`, 아니면 `b`
fn tt<'x>(a: &'x str, b: &'x str) -> &'x str {
    if ko() { a } else { b }
}

/// 사용률 그래프 (9.0.23 `sp_graph`): 바탕 + 25·50·75 % 줄 + 막대
#[allow(clippy::too_many_arguments)]
fn graph(ui: &Ui, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, a: &[u8], color: [u8; 3]) {
    let s = ui.sc;
    ui.fill(c, x, y, w, h, [11, 15, 25]);
    for q in 1..4u32 {
        ui.fill(c, x, y + h * q / 4, w, s.min(1), col::LINE);
    }
    if a.is_empty() || w == 0 {
        return;
    }
    let n = a.len() as u32;
    let bw = (w / n).max(1);
    let x0 = x + w - bw * n.min(w / bw);
    for (i, &v) in a.iter().rev().take((w / bw) as usize).enumerate() {
        let bh = h * u32::from(v.min(100)) / 100;
        if bh > 0 {
            ui.fill(c, x + w - bw * (i as u32 + 1), y + h - bh, bw, bh, color);
        }
    }
    let _ = x0;
}

fn pct(v: u32, out: &mut [u8; 8]) -> &str {
    let d = [
        b'0' + (v / 100 % 10) as u8,
        b'0' + (v / 10 % 10) as u8,
        b'0' + (v % 10) as u8,
    ];
    let at = if v >= 100 {
        0
    } else if v >= 10 {
        1
    } else {
        2
    };
    let mut n = 0;
    for &b in &d[at..] {
        out[n] = b;
        n += 1;
    }
    out[n] = b'%';
    n += 1;
    core::str::from_utf8(&out[..n]).unwrap_or("")
}

// ---------------------------------------------------------------- 새 모양 (시안 `SysView.dc.html`)

/// 카드 크기 (1280×800 기준)
const CARD_W: u32 = 1100;
const CARD_H: u32 = 730;
/// 탭 줄 높이
const TABS_H: u32 = 43;
/// 그래프·고른 항목 색
const CORE_MAIN: [u8; 3] = [0x4b, 0x8b, 0xff];
const ITEM_SEL: [u8; 3] = [0x2f, 0x5e, 0xc4];
const ITEM_BAR: [u8; 3] = [0x2f, 0x3a, 0x78];

/// 새 모양의 배치 장면 칸 (`frame` 과 같은 자리 계산)
fn scene_area_new(cw: u32, ch: u32) -> (u32, u32, u32, u32) {
    let k = Scale::of(cw, ch);
    let t = k.line();
    let (w, h) = (k.p(CARD_W).min(cw), k.p(CARD_H).min(ch));
    let (x, y) = ((cw - w) / 2, (ch - h) / 2);
    let top = y + 2 * t + k.p(65) + k.p(TABS_H);
    let cmd_y = y + h - t - k.p(42);
    (x + t, top, w - 2 * t, cmd_y.saturating_sub(top))
}

/// 막대 그래프 (바탕 없이): 오른쪽 끝이 지금
fn bars(c: &mut Canvas<'_>, x: u32, y: u32, w: u32, h: u32, a: &[u8], color: [u8; 3]) {
    if a.is_empty() || w == 0 {
        return;
    }
    let bw = (w / a.len() as u32).max(1);
    let gap = u32::from(bw > 2);
    for (i, &v) in a.iter().rev().take((w / bw) as usize).enumerate() {
        let bh = h * u32::from(v.min(100)) / 100;
        if bh > 0 {
            rect(
                c,
                x + w - bw * (i as u32 + 1),
                y + h - bh,
                bw - gap,
                bh,
                color,
            );
        }
    }
}

/// 이름(작게) + 값(크게) 넷
fn stats_new(
    c: &mut Canvas<'_>,
    k: Scale,
    x: u32,
    y: u32,
    w: u32,
    items: &[(&str, &str, [u8; 3])],
) {
    let p = |v: u32| k.p(v);
    let cw = w / items.len().max(1) as u32;
    for (i, (lab, val, vc)) in items.iter().enumerate() {
        let xx = x + i as u32 * cw;
        let max = cw.saturating_sub(p(12));
        uifont::draw(c, Face::Regular, xx, y, p(16), lab, p(12), MUTED, max);
        uifont::draw(c, Face::Regular, xx, y + p(18), p(28), val, p(20), *vc, max);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_new(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    v: &SysView,
    p_in: &PerfIn,
    d: &DeskIn,
    scene: Option<crate::sysdesk::Scene<'_>>,
    chip: &str,
) {
    let k = Scale::of(c.w, c.h);
    let p = |v: u32| k.p(v);
    let t = k.line();
    let hints: [(&str, &str); 4] = [
        ("1", tt("성능", "Performance")),
        ("2", tt("배치", "Layout")),
        ("Tab", tt("탭 바꾸기", "Switch tab")),
        ("Esc", tt("닫기", "Close")),
    ];
    let five = [
        hints[0],
        hints[1],
        ("↑/↓", tt("항목", "Item")),
        hints[2],
        hints[3],
    ];
    // 방 둘러보기 그림일 때: Space = 처음 보던 자리로 (화살표로 둘러보는 것은 누구나 아는 키라 안 적음)
    let room_on = scene.as_ref().is_some_and(|s| s.room.is_some());
    let look = [hints[0], hints[1], ("Space", tt("처음 자리", "Front view")), hints[2], hints[3]];
    let list: &[(&str, &str)] = if v.tab == 0 {
        &five
    } else if room_on {
        &look
    } else {
        &hints
    };
    let fr = frame(
        c,
        k,
        CARD_W,
        CARD_H,
        tt("시스템 보기", "System view"),
        tt(
            "책상 위 · 지금 꽂힌 주변기기",
            "Desk view - devices plugged in now",
        ),
        chip,
        list,
    );
    // 탭 줄
    let line_y = fr.body_y + p(TABS_H) - t;
    rect(c, fr.x + t, line_y, fr.w - 2 * t, t, LINE);
    let mut tx = fr.x + p(15);
    for (i, name) in [tt("성능", "Performance"), tt("배치", "Layout")]
        .iter()
        .enumerate()
    {
        let on = usize::from(v.tab) == i;
        let face = if on { Face::Semi } else { Face::Regular };
        let (ty, th) = (fr.body_y + p(8), p(34));
        let (nx, ny, ns) = (tx + p(10), ty + (th - p(18)) / 2, p(18));
        status::rrect(c, nx, ny, ns, ns, p(5), if on { ACC } else { NCHIP });
        let num = if i == 0 { "1" } else { "2" };
        let nw = uifont::width(Face::Bold, num, p(11));
        uifont::draw(
            c,
            Face::Bold,
            nx + ns.saturating_sub(nw) / 2,
            ny,
            ns,
            num,
            p(11),
            if on { ON_ACC } else { INK },
            ns,
        );
        let w = uifont::width(face, name, p(13));
        uifont::draw(
            c,
            face,
            nx + ns + p(6),
            ty,
            th,
            name,
            p(13),
            if on { INK } else { MUTED },
            w,
        );
        let tw = p(10) + ns + p(6) + w + p(10);
        if on {
            rect(c, tx, line_y.saturating_sub(t), tw, 2 * t, ACC);
        }
        tx += tw + p(4);
    }
    if v.tab == 0 {
        perf_new(c, k, &fr, v, p_in);
        return;
    }
    let area = scene_area_new(c.w, c.h);
    match scene {
        Some(sn) if sn.art.ok() || sn.room.is_some() || sn.loading.is_some() => {
            crate::sysdesk::draw_scene(c, f, sc, &sn, crate::sysdesk::scene_k(area.2, area.3), area)
        }
        _ => desk_new(c, k, area, d),
    }
}

fn perf_new(c: &mut Canvas<'_>, k: Scale, fr: &Frame, v: &SysView, inp: &PerfIn) {
    use core::fmt::Write;
    let p = |v: u32| k.p(v);
    let t = k.line();
    let top = fr.body_y + p(TABS_H) + p(16);
    let bottom = fr.cmd_y.saturating_sub(p(14));
    let hist = &inp.hist[inp.hist.len().saturating_sub(inp.n)..];
    let mhist = &inp.mem_hist[inp.mem_hist.len().saturating_sub(inp.mem_n)..];
    let iohist = &inp.io_hist[inp.io_hist.len().saturating_sub(inp.io_n)..];
    let cur = u32::from(hist.last().copied().unwrap_or(0));
    let ghz = inp.tsc_hz / 10_000_000;
    // 왼쪽 항목 셋
    let (lx, lw) = (fr.x + p(19), p(250));
    let names = ["CPU", tt("메모리", "Memory"), tt("디스크", "Disk")];
    for (i, name) in names.iter().enumerate() {
        let ih = p(60);
        let y = top + i as u32 * (ih + p(8));
        let sel = i == v.sel;
        if sel {
            status::rrect(c, lx, y, lw, ih, p(8), ITEM_SEL);
        }
        let (gx, gy, gw, gh) = (lx + p(10), y + p(8), p(76), p(44));
        boxed(c, gx, gy, gw, gh, p(6), t, LINE, DARK);
        let series: &[u8] = match i {
            0 => hist,
            1 if inp.mem.is_some() => mhist,
            2 => iohist,
            _ => &[],
        };
        bars(
            c,
            gx + t,
            gy + t,
            gw - 2 * t,
            gh - 2 * t,
            series,
            if sel { CORE_MAIN } else { ITEM_BAR },
        );
        let nx = gx + gw + p(12);
        let max = (lx + lw).saturating_sub(nx + p(6));
        uifont::draw(c, Face::Semi, nx, y + p(11), p(19), name, p(14), INK, max);
        let mut sub = Tb::new();
        match (i, inp.mem) {
            (0, _) => {
                let _ = write!(
                    sub,
                    "{}%  {}.{}{} GHz",
                    cur,
                    ghz / 100,
                    ghz / 10 % 10,
                    ghz % 10
                );
            }
            (1, Some((tot, free))) => {
                let _ = write!(
                    sub,
                    "{} / {}",
                    size_text(tot.saturating_sub(free)).s(),
                    size_text(tot).s()
                );
            }
            _ => {
                let mut pb = [0u8; 8];
                let _ = write!(
                    sub,
                    "USB {}",
                    pct(u32::from(inp.io_hist.last().copied().unwrap_or(0)), &mut pb)
                );
            }
        }
        uifont::draw(
            c,
            Face::Regular,
            nx,
            y + p(31),
            p(17),
            sub.s(),
            p(12),
            if sel { [0xdf, 0xe3, 0xff] } else { MUTED },
            max,
        );
    }
    let rx = lx + lw + p(20);
    let rw = (fr.x + fr.w).saturating_sub(rx + p(19));
    let title = names[v.sel.min(2)];
    let tw = uifont::draw(c, Face::Bold, rx, top, p(26), title, p(20), BLUE, rw);
    let side = match v.sel {
        0 => inp.cpu_name,
        2 => tt("USB 메모리 (파일 접근)", "USB drive (file access)"),
        _ => "",
    };
    let max = rw.saturating_sub(tw + p(16));
    let sw = uifont::width(Face::Regular, side, p(14)).min(max);
    uifont::draw(
        c,
        Face::Regular,
        rx + rw - sw,
        top,
        p(26),
        side,
        p(14),
        MUTED,
        max,
    );
    let mut y = top + p(30);
    let label = |c: &mut Canvas<'_>, y: u32, s: &str| {
        uifont::draw(c, Face::Regular, rx, y, p(16), s, p(12), MUTED, rw);
    };
    if v.sel == 2 {
        label(
            c,
            y,
            tt(
                "USB 활성 시간 · 최근 60초 (파일을 읽고 쓰느라 쓴 시간의 비율)",
                "USB busy time, last 60 s (share of time spent in file access)",
            ),
        );
        y += p(24);
        let gh = p(150);
        boxed(c, rx, y, rw, gh, p(6), t, LINE, DARK);
        bars(c, rx + t, y + t, rw - 2 * t, gh - 2 * t, iohist, OK);
        y += gh + p(12);
        let mut pb = [0u8; 8];
        let (mut r, mut w, mut lg) = (Tb::new(), Tb::new(), Tb::new());
        let _ = write!(r, "{}", inp.io_r);
        let _ = write!(w, "{}", inp.io_w);
        let mx = inp.io_rows.iter().map(|e| e.ms).max().unwrap_or(0);
        let _ = write!(lg, "{mx} ms");
        stats_new(
            c,
            k,
            rx,
            y,
            rw,
            &[
                (
                    tt("활성 시간", "Busy"),
                    pct(u32::from(iohist.last().copied().unwrap_or(0)), &mut pb),
                    INK,
                ),
                (tt("읽기/초", "Reads/s"), r.s(), INK),
                (tt("쓰기/초", "Writes/s"), w.s(), INK),
                (
                    tt("최근 가장 긴 접근", "Longest recent"),
                    lg.s(),
                    if mx >= IO_SLOW_MS { BADTXT } else { INK },
                ),
            ],
        );
        y += p(58);
        label(
            c,
            y,
            tt(
                "최근 쓰기와 20 ms 넘은 읽기 (47 ms 넘으면 빨강: 소리 버퍼보다 긺)",
                "Recent writes and reads over 20 ms (red = longer than the 47 ms sound buffer)",
            ),
        );
        y += p(22);
        let rh = p(22).max(1);
        let cols = [rx, rx + p(80), rx + p(140), rx + p(240)];
        let widths = [p(72), p(52), p(92), (rx + rw).saturating_sub(cols[3])];
        for (i, head) in [
            tt("시각", "Time"),
            tt("구분", "Type"),
            tt("걸린 시간", "Took"),
            tt("파일", "File"),
        ]
        .iter()
        .enumerate()
        {
            uifont::draw(c, Face::Semi, cols[i], y, rh, head, p(11), MUTED, widths[i]);
        }
        y += rh;
        rect(c, rx, y, rw, t, LINE);
        y += p(2);
        if inp.io_rows.is_empty() {
            uifont::draw(
                c,
                Face::Regular,
                rx,
                y,
                rh,
                tt("아직 기록이 없습니다", "Nothing yet"),
                p(12),
                MUTED,
                rw,
            );
        }
        for e in inp.io_rows.iter().rev() {
            if y + rh > bottom {
                break;
            }
            let (mut at, mut ms) = (Tb::new(), Tb::new());
            let _ = write!(at, "{} s", e.at_s);
            let _ = write!(ms, "{} ms", e.ms);
            let path = core::str::from_utf8(&e.path[..usize::from(e.plen).min(40)]).unwrap_or("");
            let kind = if e.write {
                tt("쓰기", "Write")
            } else {
                tt("읽기", "Read")
            };
            for (i, (s, col)) in [
                (at.s(), INK),
                (kind, INK),
                (ms.s(), if e.ms >= IO_SLOW_MS { BADTXT } else { INK }),
                (path, INK),
            ]
            .iter()
            .enumerate()
            {
                uifont::draw(c, Face::Regular, cols[i], y, rh, s, p(12), *col, widths[i]);
            }
            y += rh;
        }
        return;
    }
    let stats_h = p(48);
    if v.sel == 1 {
        let Some((tot, free)) = inp.mem else {
            label(
                c,
                y,
                tt(
                    "이 환경에서는 메모리를 읽을 수 없습니다",
                    "Memory is not available here",
                ),
            );
            return;
        };
        label(
            c,
            y,
            tt("메모리 사용률 · 최근 60초", "Memory use, last 60 s"),
        );
        y += p(24);
        let gb = bottom.saturating_sub(stats_h + p(14)).max(y + p(8));
        boxed(c, rx, y, rw, gb - y, p(6), t, LINE, DARK);
        bars(
            c,
            rx + t,
            y + t,
            rw - 2 * t,
            (gb - y).saturating_sub(2 * t),
            mhist,
            CORE_MAIN,
        );
        let used = tot.saturating_sub(free);
        let (a, b, d) = (size_text(tot), size_text(used), size_text(free));
        let mut pb = [0u8; 8];
        let use_pct = (used * 100).checked_div(tot).unwrap_or(0) as u32;
        stats_new(
            c,
            k,
            rx,
            gb + p(14),
            rw,
            &[
                (tt("전체", "Total"), a.s(), INK),
                (tt("사용 중", "In use"), b.s(), INK),
                (tt("여유", "Free"), d.s(), OK),
                (tt("사용률", "Use"), pct(use_pct, &mut pb), INK),
            ],
        );
        return;
    }
    label(
        c,
        y,
        tt("코어별 사용률 · 최근 60초", "Per-core load, last 60 s"),
    );
    y += p(26);
    let leg_h = p(40);
    let gb = bottom.saturating_sub(stats_h + leg_h).max(y + p(8));
    let nwk = inp.workers.iter().filter(|w| w.is_some()).count();
    let total = ((1 + inp.workers.len()) as u32)
        .max(inp.logical)
        .clamp(1, 24) as usize;
    let cols = match total {
        0..=2 => total,
        3..=6 => 3,
        7..=12 => 4,
        _ => 5,
    };
    let rows = total.div_ceil(cols);
    let cg = p(6);
    let cw = rw.saturating_sub((cols as u32 - 1) * cg) / cols as u32;
    let chh = ((gb - y).saturating_sub((rows as u32 - 1) * cg) / rows as u32).min(p(96));
    let mut sum = cur;
    for i in 0..total {
        let cx = rx + (i % cols) as u32 * (cw + cg);
        let cy = y + (i / cols) as u32 * (chh + cg);
        let series: Option<&[u8]> = if i == 0 {
            Some(hist)
        } else {
            inp.workers.get(i - 1).copied().flatten()
        };
        let Some(h) = series else {
            boxed(c, cx, cy, cw, chh, p(6), t, LINE, ZEBRA);
            uifont::draw(
                c,
                Face::Regular,
                cx + p(8),
                cy + p(6),
                p(16),
                tt("안 씀", "Not used"),
                p(12),
                FAINT,
                cw.saturating_sub(p(16)),
            );
            continue;
        };
        let pc = u32::from(h.last().copied().unwrap_or(0));
        if i > 0 {
            sum += pc;
        }
        boxed(c, cx, cy, cw, chh, p(6), t, LINE, DARK);
        let gh = chh.saturating_sub(p(30)).min(p(38));
        bars(
            c,
            cx + p(6),
            cy + chh.saturating_sub(p(6) + gh),
            cw.saturating_sub(p(12)),
            gh,
            h,
            if i == 0 { CORE_MAIN } else { OK },
        );
        let mut lab = Tb::new();
        if i == 0 {
            let _ = write!(lab, "{}", tt("코어 1 (본체)", "Core 1 (main)"));
        } else {
            let _ = write!(lab, "{}{}", tt("코어 ", "Core "), i + 1);
        }
        let mut tb = [0u8; 8];
        let pt = pct(pc, &mut tb);
        let pw = uifont::width(Face::Semi, pt, p(12));
        uifont::draw(
            c,
            Face::Regular,
            cx + p(8),
            cy + p(6),
            p(16),
            lab.s(),
            p(12),
            INK,
            cw.saturating_sub(pw + p(20)),
        );
        uifont::draw(
            c,
            Face::Semi,
            cx + cw.saturating_sub(pw + p(8)),
            cy + p(6),
            p(16),
            pt,
            p(12),
            INK,
            pw,
        );
    }
    // 범례 (칸 바로 아래)
    let end = y + rows as u32 * (chh + cg);
    let ly = end + p(6);
    rect(c, rx, ly + p(3), p(10), p(10), CORE_MAIN);
    let mut x2 = rx + p(16);
    x2 += uifont::draw(
        c,
        Face::Regular,
        x2,
        ly,
        p(16),
        tt("MSX 본체", "MSX main"),
        p(12),
        MUTED,
        rw,
    ) + p(18);
    if nwk > 0 {
        rect(c, x2, ly + p(3), p(10), p(10), OK);
        uifont::draw(
            c,
            Face::Regular,
            x2 + p(16),
            ly,
            p(16),
            tt(
                "일꾼 코어 (화면 · MIDI 합성)",
                "Worker cores (video, MIDI synth)",
            ),
            p(12),
            MUTED,
            (rx + rw).saturating_sub(x2 + p(16)),
        );
    }
    let used_n = 1 + nwk as u32;
    let (mut avg, mut clk, mut cu) = (Tb::new(), Tb::new(), Tb::new());
    let _ = write!(avg, "{}%", sum / used_n);
    let _ = write!(clk, "{}.{}{} GHz", ghz / 100, ghz / 10 % 10, ghz % 10);
    let _ = write!(cu, "{total} / {used_n}");
    let mut sp = [0u8; 8];
    let mut temp = Tb::new();
    match inp.temp_c {
        Some(v) => {
            let _ = write!(temp, "{v} °C");
        }
        None => {
            let _ = write!(temp, "-");
        }
    }
    stats_new(
        c,
        k,
        rx,
        ly + p(28),
        rw,
        &[
            (tt("쓰는 코어 평균", "Avg of used cores"), avg.s(), INK),
            (tt("기준 속도", "Base clock"), clk.s(), INK),
            (tt("MSX 속도", "MSX speed"), pct(inp.speed, &mut sp), OK),
            (tt("코어 / 쓰는 코어", "Cores / used"), cu.s(), INK),
            (tt("CPU 온도", "CPU temperature"), temp.s(), INK),
        ],
    );
}

/// 그림 파일이 없을 때의 책상: 벽·책상, 모니터, 본체(글쇠), MIDI 상자, 꽂힌 장치 칩
fn desk_new(c: &mut Canvas<'_>, k: Scale, area: (u32, u32, u32, u32), d: &DeskIn) {
    let p = |v: u32| k.p(v);
    let t = k.line();
    let (ax, ay, aw, ah) = area;
    let wall = ah * 54 / 100;
    rect(c, ax, ay, aw, wall, [0xe9, 0xeb, 0xf5]);
    let dh = (ah - wall).max(1);
    for i in 0..dh {
        let m = |a: u32, b: u32| ((a * (dh - i) + b * i) / dh) as u8;
        rect(
            c,
            ax,
            ay + wall + i,
            aw,
            1,
            [m(0xd9, 0xb8), m(0xc0, 0x97), m(0x9a, 0x6a)],
        );
    }
    // 시안 자리(1098×560)를 칸 가운데에
    let x0 = ax + aw.saturating_sub(p(1098)) / 2;
    let y0 = ay + ah.saturating_sub(p(560)) / 2;
    let x = |v: u32| x0 + p(v);
    let y = |v: u32| y0 + p(v);
    let (case, edge) = ([0xe2, 0xdc, 0xcd], [0xc6, 0xbf, 0xae]);
    // 모니터
    boxed(c, x(400), y(34), p(280), p(230), p(14), 2 * t, edge, case);
    rect(c, x(416), y(50), p(248), p(184), [0x22, 0x22, 0x22]);
    rect(c, x(418), y(52), p(244), p(180), [0x59, 0x55, 0xe0]);
    status::rrect(c, x(656), y(244), p(8), p(8), p(4), OK);
    rect(c, x(470), y(264), p(140), p(20), [0xd1, 0xca, 0xb8]);
    status::rrect(c, x(440), y(284), p(200), p(8), p(4), edge);
    // 본체
    boxed(
        c,
        x(320),
        y(340),
        p(440),
        p(130),
        p(10),
        2 * t,
        [0xb3, 0xad, 0x9e],
        [0xc9, 0xc3, 0xb5],
    );
    status::rrect(c, x(334), y(350), p(412), p(30), p(5), [0x3a, 0x3a, 0x44]);
    uifont::draw(
        c,
        Face::Bold,
        x(346),
        y(350),
        p(30),
        d.machine,
        p(12),
        INK,
        p(388),
    );
    for row in 0..3 {
        for i in 0..18 {
            status::rrect(
                c,
                x(334 + i * 23),
                y(390 + row * 17),
                p(20),
                p(12),
                p(2),
                [0xeb, 0xe5, 0xd6],
            );
        }
    }
    let ink = [0x2a, 0x2d, 0x3a];
    let w = uifont::width(Face::Regular, d.machine, p(14)).min(p(440));
    uifont::draw(
        c,
        Face::Regular,
        x(540).saturating_sub(w / 2),
        y(484),
        p(20),
        d.machine,
        p(14),
        ink,
        p(440),
    );
    if let Some(m) = d.midi {
        boxed(
            c,
            x(820),
            y(190),
            p(220),
            p(36),
            p(8),
            t,
            [0xb3, 0xad, 0x9e],
            case,
        );
        uifont::draw(
            c,
            Face::Regular,
            x(832),
            y(190),
            p(36),
            m,
            p(13),
            ink,
            p(180),
        );
        status::rrect(c, x(1020), y(204), p(8), p(8), p(4), OK);
        uifont::draw(
            c,
            Face::Regular,
            x(820),
            y(230),
            p(18),
            "MIDI",
            p(12),
            ink,
            p(80),
        );
    }
    // 꽂힌 장치 (오른쪽에 차례로)
    for (i, (name, val)) in d.items.iter().take(6).enumerate() {
        let cy = y(256 + i as u32 * 46);
        status::rrect(c, x(800), cy, p(260), p(40), p(6), [0x22, 0x2a, 0x44]);
        uifont::draw(
            c,
            Face::Regular,
            x(810),
            cy + p(3),
            p(16),
            name,
            p(11),
            MUTED,
            p(240),
        );
        uifont::draw(
            c,
            Face::Regular,
            x(810),
            cy + p(20),
            p(17),
            val,
            p(12),
            INK,
            p(240),
        );
    }
}

/// 배치 장면이 들어갈 칸 `(x, y, w, h)` — 그리기와 그림 읽기(배율 계산)가 같은 값을 쓴다
pub fn scene_area(cw: u32, ch: u32, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
    if uifont::ready() {
        return scene_area_new(cw, ch);
    }
    let ui = Ui::new(f, sc);
    let (m, s) = (10 * sc, sc);
    let (ow, oh) = (
        if cw > 2 * m { cw - 2 * m } else { cw },
        if ch > 2 * m + 6 * s {
            ch - 2 * m - 6 * s
        } else {
            ch
        },
    );
    let b_x = m + s;
    let b_y = m + ui.head_h() + 2 * s;
    let b_w = ow.saturating_sub(2 * s);
    let top = b_y + 4 * s + ui.tabs_h() + 10 * s;
    let cmd_y = (m + oh).saturating_sub(ui.cmdbar_h() + 2 * s);
    let bottom = cmd_y.saturating_sub(10 * s);
    let y = top.saturating_sub(10 * s);
    (
        b_x + s,
        y,
        b_w.saturating_sub(2 * s),
        (bottom + 10 * s).saturating_sub(y),
    )
}

/// 그린다. `chip` = 머리 오른쪽 칩 (화면 크기). 돌려줌 = 그린 사각형(화면 전체)
#[allow(clippy::too_many_arguments)]
pub fn draw(
    c: &mut Canvas<'_>,
    f: &Font,
    sc: u32,
    v: &SysView,
    p: &PerfIn,
    d: &DeskIn,
    scene: Option<crate::sysdesk::Scene<'_>>,
    chip: &str,
) -> (u32, u32, u32, u32) {
    if uifont::ready() {
        draw_new(c, f, sc, v, p, d, scene, chip);
        return (0, 0, c.w, c.h);
    }
    let ui = Ui::new(f, sc);
    let (s, lh) = (sc, f.height * sc);
    let room_on = scene.as_ref().is_some_and(|s| s.room.is_some());
    let o = ui.full_rect(c);
    ui.backdrop(c);
    let b = ui.card(
        c,
        o.x,
        o.y,
        o.w,
        o.h,
        tt("시스템 보기", "System view"),
        tt(
            "책상 위 · 지금 꽂힌 주변기기",
            "Desk view - devices plugged in now",
        ),
        chip,
    );
    let cmd_y = o.y + o.h - ui.cmdbar_h() - 2 * s;
    ui.tabs(
        c,
        b.x,
        b.y + 4 * s,
        b.w,
        &[tt("성능", "Performance"), tt("배치", "Layout")],
        usize::from(v.tab),
        false,
    );
    let top = b.y + 4 * s + ui.tabs_h() + 10 * s;
    let bottom = cmd_y.saturating_sub(10 * s);
    if v.tab == 0 {
        perf_page(&ui, c, b.x, b.w, top, bottom, v, p);
    } else {
        match scene {
            // USB 그림(Icons\Sysview·Machines)이 있으면 책상 그림, 없으면 내장 간단한 그림
            Some(sn) if sn.art.ok() || sn.room.is_some() || sn.loading.is_some() => {
                let area = scene_area(c.w, c.h, f, sc);
                crate::sysdesk::draw_scene(
                    c,
                    f,
                    sc,
                    &sn,
                    crate::sysdesk::scene_k(area.2, area.3),
                    area,
                );
            }
            _ => desk_page(&ui, c, b.x, b.w, top, bottom, d),
        }
    }
    let hints: [(&str, &str); 4] = [
        ("1", tt("성능", "Performance")),
        ("2", tt("배치", "Layout")),
        ("Tab", tt("탭 바꾸기", "Switch tab")),
        ("Esc", tt("닫기", "Close")),
    ];
    let list: &[(&str, &str)] = if v.tab == 0 {
        &[
            hints[0],
            hints[1],
            ("↑/↓", tt("항목", "Item")),
            hints[2],
            hints[3],
        ]
    } else if room_on {
        &[hints[0], hints[1], ("Space", tt("처음 자리", "Front view")), hints[2], hints[3]]
    } else {
        &hints
    };
    ui.cmdbar(c, o.x + s, cmd_y, o.w - 2 * s, list);
    let _ = lh;
    (0, 0, c.w, c.h)
}

/// 작은 고정 글 칸 (`write!` 로 채움, 넘치면 버림)
struct Tb {
    b: [u8; 48],
    n: usize,
}

impl Tb {
    fn new() -> Self {
        Self { b: [0; 48], n: 0 }
    }
    fn s(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

impl core::fmt::Write for Tb {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

/// 바이트 → "2.4 GB" / "512 MB" (9.0.23 `sp_size`)
fn size_text(by: u64) -> Tb {
    use core::fmt::Write;
    let mut o = Tb::new();
    if by >= 1 << 30 {
        let x10 = (by * 10) >> 30;
        let _ = write!(o, "{}.{} GB", x10 / 10, x10 % 10);
    } else {
        let _ = write!(o, "{} MB", by >> 20);
    }
    o
}

/// 이름 칸 + 값 줄 몇 개 (라벨은 흐리게, 값은 밝게)
fn stat_row(ui: &Ui, c: &mut Canvas<'_>, x: u32, y: u32, w: u32, items: &[(&str, &str, [u8; 3])]) {
    let (s, lh) = (ui.sc, ui.lh());
    let cw = w / items.len().max(1) as u32;
    for (i, (lab, val, vc)) in items.iter().enumerate() {
        let xx = x + i as u32 * cw;
        ui.text_fit(c, xx, y, lab, col::MUTED, cw.saturating_sub(6 * s));
        ui.text_fit(c, xx, y + lh, val, *vc, cw.saturating_sub(6 * s));
    }
}

#[allow(clippy::too_many_arguments)]
fn perf_page(
    ui: &Ui,
    c: &mut Canvas<'_>,
    bx: u32,
    bw: u32,
    top: u32,
    bottom: u32,
    v: &SysView,
    p: &PerfIn,
) {
    use core::fmt::Write;
    let (s, lh) = (ui.sc, ui.lh());
    let pad = 14 * s;
    let (lx, lw) = (bx + pad, bw * 24 / 100);
    let (ih, gap) = (2 * lh + 16 * s, 6 * s);
    let hist = &p.hist[p.hist.len().saturating_sub(p.n)..];
    let mhist = &p.mem_hist[p.mem_hist.len().saturating_sub(p.mem_n)..];
    let cur = u32::from(hist.last().copied().unwrap_or(0));
    let ghz = p.tsc_hz / 10_000_000;
    let mut tb = [0u8; 8];
    let mem_pct = p.mem.map_or(0, |(t, f)| {
        (t.saturating_sub(f) * 100).checked_div(t).unwrap_or(0) as u32
    });
    for i in 0..3usize {
        let y = top + i as u32 * (ih + gap);
        if y + ih > bottom {
            break;
        }
        let sel = i == v.sel;
        ui.rrect(c, lx, y, lw, ih, 6 * s, if sel { ACC2 } else { col::HEAD });
        let (mw, mh) = (ih * 3 / 2, ih - 12 * s);
        let none: &[u8] = &[];
        let (series, color) = match i {
            0 => (hist, col::ACC),
            1 if p.mem.is_some() => (mhist, ACC2),
            2 => (
                &p.io_hist[p.io_hist.len().saturating_sub(p.io_n)..],
                col::OK,
            ),
            _ => (none, col::FAINT),
        };
        graph(ui, c, lx + 6 * s, y + 6 * s, mw, mh, series, color);
        let name = match i {
            0 => "CPU",
            1 => tt("메모리", "Memory"),
            _ => tt("디스크", "Disk"),
        };
        let tx = lx + 6 * s + mw + 10 * s;
        let maxw = (lx + lw).saturating_sub(tx + 6 * s);
        ui.text_fit(
            c,
            tx,
            y + 4 * s,
            name,
            if sel { WHITE } else { col::TEXT },
            maxw,
        );
        let mut sub = Tb::new();
        match (i, p.mem) {
            (0, _) => {
                let _ = write!(
                    sub,
                    "{}%  {}.{}{} GHz",
                    cur,
                    ghz / 100,
                    ghz / 10 % 10,
                    ghz % 10
                );
            }
            (1, Some((tot, free))) => {
                let _ = write!(
                    sub,
                    "{} / {}",
                    size_text(tot.saturating_sub(free)).s(),
                    size_text(tot).s()
                );
            }
            _ => {
                let mut pb = [0u8; 8];
                let _ = write!(
                    sub,
                    "USB {}",
                    pct(u32::from(p.io_hist.last().copied().unwrap_or(0)), &mut pb)
                );
            }
        }
        ui.text_fit(
            c,
            tx,
            y + 4 * s + lh,
            sub.s(),
            if sel { WHITE } else { col::MUTED },
            maxw,
        );
    }
    ui.fill(
        c,
        lx + lw + 12 * s,
        top,
        s,
        bottom.saturating_sub(top),
        col::LINE,
    );
    let (rx, rw) = (
        lx + lw + 28 * s,
        (bx + bw).saturating_sub(pad + lx + lw + 28 * s),
    );
    let title = match v.sel {
        0 => "CPU",
        1 => tt("메모리", "Memory"),
        _ => tt("디스크", "Disk"),
    };
    ui.text_fit(c, rx, top, title, col::ACC, rw);
    if v.sel == 0 {
        let w = ui.tw(p.cpu_name).min(rw * 3 / 4);
        ui.text_fit(c, rx + rw - w, top, p.cpu_name, col::MUTED, w);
    } else if v.sel == 2 {
        let l = tt("USB 메모리 (파일 접근)", "USB drive (file access)");
        let w = ui.tw(l).min(rw * 3 / 4);
        ui.text_fit(c, rx + rw - w, top, l, col::MUTED, w);
    }
    let mut y = top + lh + 10 * s;
    if v.sel == 2 {
        io_page(ui, c, rx, y, rw, bottom, p);
        return;
    }
    let stats_h = 2 * lh + 14 * s;
    if v.sel == 1 {
        let Some((tot, free)) = p.mem else {
            ui.text(
                c,
                rx,
                y,
                tt(
                    "이 환경에서는 메모리를 읽을 수 없습니다",
                    "Memory is not available here",
                ),
                col::FAINT,
            );
            return;
        };
        ui.text_fit(
            c,
            rx,
            y,
            tt("메모리 사용률 · 최근 60초", "Memory use, last 60 s"),
            col::MUTED,
            rw,
        );
        y += lh + 6 * s;
        let gb = if bottom > stats_h + y + 12 * s {
            bottom - stats_h - 8 * s
        } else {
            y + 8 * s
        };
        ui.rframe(
            c,
            rx,
            y,
            rw,
            gb.saturating_sub(y),
            4 * s,
            col::LINE,
            [11, 15, 25],
        );
        graph(
            ui,
            c,
            rx + s,
            y + s,
            rw.saturating_sub(2 * s),
            gb.saturating_sub(y + 2 * s),
            mhist,
            ACC2,
        );
        let used = tot.saturating_sub(free);
        let (a, b, d) = (size_text(tot), size_text(used), size_text(free));
        let mut pb = [0u8; 8];
        stat_row(
            ui,
            c,
            rx,
            gb + 8 * s,
            rw,
            &[
                (tt("전체", "Total"), a.s(), col::TEXT),
                (tt("사용 중", "In use"), b.s(), col::TEXT),
                (tt("여유", "Free"), d.s(), col::OK),
                (tt("사용률", "Use"), pct(mem_pct, &mut pb), col::TEXT),
            ],
        );
        return;
    }
    ui.text_fit(
        c,
        rx,
        y,
        tt("코어별 사용률 · 최근 60초", "Per-core load, last 60 s"),
        col::MUTED,
        rw,
    );
    y += lh + 6 * s;
    let leg_h = lh + 10 * s;
    let gb = if bottom > stats_h + leg_h + y + 12 * s {
        bottom - stats_h - leg_h - 8 * s
    } else {
        y + 8 * s
    };
    // 코어 칸들 (9.0.23 작업 관리자 모양): 본체 + 일꾼, 나머지는 어둡게 "안 씀"
    let nwk = p.workers.iter().filter(|w| w.is_some()).count();
    let total = ((1 + p.workers.len()) as u32).max(p.logical).clamp(1, 24) as usize;
    let cols = if total <= 2 {
        total
    } else if total <= 6 {
        3
    } else if total <= 12 {
        4
    } else {
        5
    };
    let rows = total.div_ceil(cols);
    let cg = 5 * s;
    let cw = rw.saturating_sub((cols as u32 - 1) * cg) / cols as u32;
    let chh = gb.saturating_sub(y).saturating_sub((rows as u32 - 1) * cg) / rows as u32;
    let mut sum = cur;
    for k in 0..total {
        let cx = rx + (k % cols) as u32 * (cw + cg);
        let cy = y + (k / cols) as u32 * (chh + cg);
        let series: Option<&[u8]> = if k == 0 {
            Some(hist)
        } else {
            p.workers.get(k - 1).copied().flatten()
        };
        if let Some(h) = series {
            let pc = u32::from(h.last().copied().unwrap_or(0));
            if k > 0 {
                sum += pc;
            }
            ui.rframe(c, cx, cy, cw, chh, 4 * s, col::LINE, [11, 15, 25]);
            graph(
                ui,
                c,
                cx + s,
                cy + lh + 6 * s,
                cw.saturating_sub(2 * s),
                chh.saturating_sub(lh + 8 * s),
                h,
                if k == 0 { col::ACC } else { col::OK },
            );
            let mut lab = Tb::new();
            if k == 0 {
                let _ = write!(lab, "{}", tt("코어 1 (본체)", "Core 1 (main)"));
            } else {
                let _ = write!(lab, "{}{}", tt("코어 ", "Core "), k + 1);
            }
            ui.text_fit(
                c,
                cx + 4 * s,
                cy + 2 * s,
                lab.s(),
                WHITE,
                cw.saturating_sub(8 * s),
            );
            let pt = pct(pc, &mut tb);
            let w = ui.tw(pt);
            ui.text(c, cx + cw - w - 4 * s, cy + 2 * s, pt, WHITE);
        } else {
            ui.rframe(c, cx, cy, cw, chh, 4 * s, col::LINE, col::CARD);
            ui.text(
                c,
                cx + 4 * s,
                cy + 2 * s,
                tt("안 씀", "Not used"),
                col::FAINT,
            );
        }
    }
    // 범례
    let ly = gb + 8 * s;
    ui.rrect(c, rx, ly + lh / 2 - 4 * s, 8 * s, 8 * s, 2 * s, col::ACC);
    ui.text(c, rx + 14 * s, ly, tt("MSX 본체", "MSX main"), col::MUTED);
    if nwk > 0 {
        let x2 = rx + 14 * s + ui.tw(tt("MSX 본체", "MSX main")) + 18 * s;
        ui.rrect(c, x2, ly + lh / 2 - 4 * s, 8 * s, 8 * s, 2 * s, col::OK);
        ui.text_fit(
            c,
            x2 + 14 * s,
            ly,
            tt(
                "일꾼 코어 (화면 · MIDI 합성)",
                "Worker cores (video, MIDI synth)",
            ),
            col::MUTED,
            (rx + rw).saturating_sub(x2 + 14 * s),
        );
    }
    // 수치 넷
    let used_n = 1 + nwk as u32;
    let mut avg = Tb::new();
    let _ = write!(avg, "{}%", sum / used_n);
    let mut clk = Tb::new();
    let _ = write!(clk, "{}.{}{} GHz", ghz / 100, ghz / 10 % 10, ghz % 10);
    let mut sp = [0u8; 8];
    let mut cu = Tb::new();
    let _ = write!(cu, "{} / {}", total, used_n);
    stat_row(
        ui,
        c,
        rx,
        ly + lh + 10 * s,
        rw,
        &[
            (
                tt("쓰는 코어 평균", "Avg of used cores"),
                avg.s(),
                col::TEXT,
            ),
            (tt("기준 속도", "Base clock"), clk.s(), col::TEXT),
            (tt("MSX 속도", "MSX speed"), pct(p.speed, &mut sp), col::OK),
            (tt("코어 / 쓰는 코어", "Cores / used"), cu.s(), col::TEXT),
        ],
    );
}

/// 디스크 쪽 (9.0.23 `draw_sysperf` 의 디스크 부분): USB 활성 시간 그래프, 수치 넷, 최근 쓰기와 느린 읽기 표
fn io_page(ui: &Ui, c: &mut Canvas<'_>, rx: u32, mut y: u32, rw: u32, bottom: u32, p: &PerfIn) {
    use core::fmt::Write;
    let (s, lh) = (ui.sc, ui.lh());
    ui.text_fit(
        c,
        rx,
        y,
        tt(
            "USB 활성 시간 · 최근 60초 (파일을 읽고 쓰느라 쓴 시간의 비율)",
            "USB busy time, last 60 s (share of time spent in file access)",
        ),
        col::MUTED,
        rw,
    );
    y += lh + 6 * s;
    let gh = ((bottom.saturating_sub(y)) * 30 / 100).max(36 * s);
    ui.rframe(c, rx, y, rw, gh, 4 * s, col::LINE, [11, 15, 25]);
    let hist = &p.io_hist[p.io_hist.len().saturating_sub(p.io_n)..];
    graph(
        ui,
        c,
        rx + s,
        y + s,
        rw.saturating_sub(2 * s),
        gh.saturating_sub(2 * s),
        hist,
        col::OK,
    );
    y += gh + 12 * s;
    let mut pb = [0u8; 8];
    let (mut r, mut w, mut lg) = (Tb::new(), Tb::new(), Tb::new());
    let _ = write!(r, "{}", p.io_r);
    let _ = write!(w, "{}", p.io_w);
    let mx = p.io_rows.iter().map(|e| e.ms).max().unwrap_or(0);
    let _ = write!(lg, "{} ms", mx);
    stat_row(
        ui,
        c,
        rx,
        y,
        rw,
        &[
            (
                tt("활성 시간", "Busy"),
                pct(u32::from(hist.last().copied().unwrap_or(0)), &mut pb),
                col::TEXT,
            ),
            (tt("읽기/초", "Reads/s"), r.s(), col::TEXT),
            (tt("쓰기/초", "Writes/s"), w.s(), col::TEXT),
            (
                tt("최근 가장 긴 접근", "Longest recent"),
                lg.s(),
                if mx >= IO_SLOW_MS {
                    col::BAD
                } else {
                    col::TEXT
                },
            ),
        ],
    );
    y += 2 * lh + 16 * s;
    ui.text_fit(
        c,
        rx,
        y,
        tt(
            "최근 쓰기와 20 ms 넘은 읽기 (47 ms 넘으면 빨강: 소리 버퍼보다 긺)",
            "Recent writes and reads over 20 ms (red = longer than the 47 ms sound buffer)",
        ),
        col::MUTED,
        rw,
    );
    y += lh + 6 * s;
    let rh = lh + 4 * s;
    let (c2, c3, c4) = (rx + 70 * s, rx + 110 * s, rx + 190 * s);
    ui.fill(c, rx, y + rh - s.max(1), rw, s.max(1), col::LINE);
    ui.text_fit(c, rx, y + 2 * s, tt("시각", "Time"), col::MUTED, 64 * s);
    ui.text_fit(c, c2, y + 2 * s, tt("구분", "Type"), col::MUTED, 36 * s);
    ui.text_fit(
        c,
        c3,
        y + 2 * s,
        tt("걸린 시간", "Took"),
        col::MUTED,
        76 * s,
    );
    ui.text_fit(
        c,
        c4,
        y + 2 * s,
        tt("파일", "File"),
        col::MUTED,
        (rx + rw).saturating_sub(c4),
    );
    y += rh;
    if p.io_rows.is_empty() {
        ui.text_fit(
            c,
            rx,
            y + 4 * s,
            tt("아직 기록이 없습니다", "Nothing yet"),
            col::MUTED,
            rw,
        );
    }
    for e in p.io_rows.iter().rev() {
        if y + rh > bottom {
            break;
        }
        let mut tb = Tb::new();
        let _ = write!(tb, "{} s", e.at_s);
        ui.text_fit(c, rx, y + 2 * s, tb.s(), col::TEXT, 64 * s);
        ui.text_fit(
            c,
            c2,
            y + 2 * s,
            if e.write {
                tt("쓰기", "Write")
            } else {
                tt("읽기", "Read")
            },
            col::TEXT,
            36 * s,
        );
        let mut ms = Tb::new();
        let _ = write!(ms, "{} ms", e.ms);
        ui.text_fit(
            c,
            c3,
            y + 2 * s,
            ms.s(),
            if e.ms >= IO_SLOW_MS {
                col::BAD
            } else {
                col::TEXT
            },
            76 * s,
        );
        let path = core::str::from_utf8(&e.path[..usize::from(e.plen).min(40)]).unwrap_or("");
        ui.text_fit(
            c,
            c4,
            y + 2 * s,
            path,
            col::TEXT,
            (rx + rw).saturating_sub(c4),
        );
        y += rh;
    }
}

fn desk_page(ui: &Ui, c: &mut Canvas<'_>, bx: u32, bw: u32, top: u32, bottom: u32, d: &DeskIn) {
    let (s, lh) = (ui.sc, ui.lh());
    let h = bottom.saturating_sub(top);
    // 벽(위 60%)과 책상(아래)
    let wall_h = h * 60 / 100;
    ui.fill(
        c,
        bx + s,
        top,
        bw.saturating_sub(2 * s),
        wall_h,
        [239, 241, 243],
    );
    for i in 0..(h - wall_h) {
        let k = 255 - 40 * i / (h - wall_h).max(1);
        c.fill_rect(
            bx + s,
            top + wall_h + i,
            bw.saturating_sub(2 * s),
            1,
            rgb([
                (222 * k / 255) as u8,
                (200 * k / 255) as u8,
                (160 * k / 255) as u8,
            ]),
        );
    }
    // 모니터
    let (mw, mh) = (bw * 20 / 100, h * 38 / 100);
    let mx = bx + bw / 2 - mw / 2;
    let my = top + wall_h / 2 - mh / 2;
    ui.rrect(c, mx, my, mw, mh, 8 * s, [230, 226, 214]);
    ui.rrect(
        c,
        mx + 10 * s,
        my + 10 * s,
        mw - 20 * s,
        mh - 30 * s,
        2 * s,
        [91, 98, 220],
    );
    ui.fill(
        c,
        mx + mw / 2 - 30 * s,
        my + mh,
        60 * s,
        10 * s,
        [205, 200, 188],
    );
    // 본체
    let (kw, kh) = (bw * 24 / 100, h * 12 / 100);
    let kx = bx + bw / 2 - kw / 2;
    let ky = top + wall_h + (h - wall_h) / 6;
    ui.rrect(c, kx, ky, kw, kh, 6 * s, [150, 146, 136]);
    ui.rrect(
        c,
        kx + 10 * s,
        ky + 6 * s,
        kw - 20 * s,
        kh / 3,
        3 * s,
        [90, 88, 84],
    );
    let tw = ui.tw(d.machine);
    ui.text(
        c,
        bx + bw / 2 - tw / 2,
        ky + kh + 12 * s,
        d.machine,
        [40, 40, 44],
    );
    // 꽂힌 장치 칩들 (본체 위에)
    let mut cx = kx;
    for (name, val) in d.items {
        let w = ui.tw(name).max(ui.tw(val)) + 20 * s;
        if cx + w > kx + kw + bw / 3 {
            break;
        }
        ui.rrect(c, cx, ky - lh - 14 * s, w, lh + 8 * s, 4 * s, [60, 67, 80]);
        ui.text_fit(
            c,
            cx + 10 * s,
            ky - lh - 10 * s,
            if val.is_empty() { name } else { val },
            WHITE,
            w,
        );
        cx += w + 6 * s;
    }
    if let Some(m) = d.midi {
        let w = ui.tw(m) + 40 * s;
        let x = bx + bw - w - 20 * s;
        ui.rframe(
            c,
            x,
            top + wall_h - lh - 20 * s,
            w,
            lh + 12 * s,
            4 * s,
            [140, 140, 130],
            [225, 222, 208],
        );
        ui.text(c, x + 12 * s, top + wall_h - lh - 14 * s, m, [30, 30, 30]);
        let _ = FIELD;
    }
    let _ = (ROWSEL, CHIP, status::ic::CART);
}


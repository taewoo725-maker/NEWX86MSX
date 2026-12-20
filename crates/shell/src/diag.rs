// made in Kim.T.W. 수정일 : 2026-12-20
//! 진단 글 (S2e-1) — 9.0.23 `LOG\DIAG.TXT`(`fe_sys.inc diag_save_now`)와 같은 꼴: 머리 + `== 구역 ==` 줄들, 줄 끝 CRLF.
//! R 에 있는 것만 담는다(MIDI·V9968·네트워크·MP 시험 줄은 없음). 같은 글을 F10 "시스템 보기" 창이 화면에 보이고,
//! 설정 `LogDiag=1`(9.0.23 키)이면 부팅 USB `LOG\DIAG.TXT` 에 쓴다(켠 뒤 10 초·1 분마다·끝낼 때, 창에서 "진단 저장").

use crate::audio::Writer;
use crate::perf::{N_SEC, Perf, SEC_NAMES};
use crate::settings::Mixer;
use crate::stfile::Media;
use core::fmt::{Result, Write};
use msx_core::msx::Ch;

/// 화면 출력
#[derive(Clone, Copy, Debug, Default)]
pub struct Video {
    pub w: u32,
    pub h: u32,
    pub bgr: bool,
    pub mm_w: u32,
    pub mm_h: u32,
    pub img_w: u32,
    pub img_h: u32,
    pub x0: u32,
    pub y0: u32,
    pub blt_us: u64,
    pub copy_us: u64,
    pub wc_pages: u64,
    pub direct: bool,
}

/// 진단 글에 들어갈 것 (값을 모아 넘김 — 펌웨어를 모름)
/// V9990 상태 요약 (V3)
#[derive(Clone, Copy, Debug)]
pub struct V9Info<'a> {
    pub regs: &'a [u8],
    pub mode: u8,
    pub shown: bool,
    pub sysreset: u8,
    pub pending: u8,
    /// 지금 화면이 V9990 인가
    pub on_screen: bool,
}

/// Geo3D 요약 (G4): 마지막 RUN 의 건너뜀·그림·버림 개수(카운터 4Ah~4Fh)와 지금 RUN 중인가
#[derive(Clone, Copy, Debug)]
pub struct G3Info {
    pub skip: u16,
    pub draw: u16,
    pub cull: u16,
    pub busy: bool,
}

pub struct Diag<'a> {
    pub version: &'a str,
    pub uptime_ms: u64,
    pub frames: u64,
    pub late: u64,
    pub resync: u64,
    /// 초당 프레임 × 100
    pub fps_x100: u64,
    pub busy_pct: u64,
    pub perf: &'a Perf,
    pub video: Video,
    pub machine: &'a str,
    pub machine_id: &'a str,
    pub vdp_kind: &'a str,
    pub vdp_reg: &'a [u8],
    pub vdp_stat: &'a [u8],
    /// Gfx9000 (V9990) — 꽂혀 있을 때만 (V3)
    pub v9: Option<V9Info<'a>>,
    /// Geo3D — V9968 이 켜져 있을 때만 (G4)
    pub g3: Option<G3Info>,
    pub media: &'a Media,
    pub snd_status: &'a str,
    pub snd_codec: &'a str,
    pub snd: &'a Writer,
    /// 장치가 가져간 속도(Hz)
    pub snd_dev_hz: u64,
    pub mixer: &'a Mixer,
    /// 이 기계에 있는 음원 (`Ch::ALL` 차례)
    pub present: [bool; Ch::N],
    pub usb: &'a str,
    pub keys: &'a str,
    pub state_log: &'a [(&'a str, u64, u16)],
    /// 기종 설정 (시스템 보기의 "기계·슬롯 배치" 구역 — UI-2)
    pub prof: Option<&'a msx_core::profile::Profile<'a>>,
    /// 프레임 프로파일러 요약 한 줄 (시험판만 씀, 제품판은 빈 글)
    pub frame_prof: &'a str,
}

fn hex_row(w: &mut dyn Write, label: &str, first: usize, v: &[u8]) -> Result {
    write!(w, "{label}{first:02}-{:02}:", first + v.len().max(1) - 1)?;
    for b in v {
        write!(w, " {b:02X}")?;
    }
    w.write_str("\r\n")
}

/// 진단 글 전체를 쓴다
pub fn write(d: &Diag<'_>, w: &mut dyn Write) -> Result {
    let p = d.perf;
    // 첫 줄: 시험판은 파일(DIAG.TXT)로도 쓰므로 그 이름을, 제품판은 시스템 보기 글이라 파일 이름 없이
    write!(w, "{} - SYSTEM VIEW\r\n", d.version)?;
    write!(
        w,
        "uptime {}.{} s\r\n",
        d.uptime_ms / 1000,
        d.uptime_ms % 1000 / 100
    )?;

    // 요약: 문제가 될 만한 것만 한 줄씩 (9.0.23 SUM)
    w.write_str("== SUM ==\r\n")?;
    if d.snd_status != "snd: on" {
        write!(w, "sound  OFF ({})\r\n", d.snd_status)?;
    } else if d.snd.under > 0 || d.snd.over > 0 {
        write!(
            w,
            "sound  GLITCH under {} over {}\r\n",
            d.snd.under, d.snd.over
        )?;
    } else {
        w.write_str("sound  OK\r\n")?;
    }
    if d.late > 0 || d.resync > 0 {
        write!(
            w,
            "video  LATE {} of {} frames, resync {}\r\n",
            d.late, d.frames, d.resync
        )?;
    } else {
        write!(w, "video  OK ({} frames)\r\n", d.frames)?;
    }
    write!(w, "usb    {}\r\n", d.usb)?;

    if let Some(pf) = d.prof {
        write_machine(pf, w)?;
    }

    w.write_str("== PERF ==\r\n")?;
    write!(
        w,
        "{} S1a: frames {}, late {}, resync {}\r\n",
        concat!("X86MSX R", env!("CARGO_PKG_VERSION")),
        d.frames, d.late, d.resync
    )?;
    write!(
        w,
        "speed {}.{:02} fps, busy {}%\r\n",
        d.fps_x100 / 100,
        d.fps_x100 % 100,
        d.busy_pct
    )?;
    write!(
        w,
        "perf: busy avg {} us max {} us, per frame core {} audio {} video {} input {} us, max gap {} us\r\n",
        p.avg_busy_us(),
        p.max_busy_us(),
        p.avg_us(crate::perf::Sec::Core),
        p.avg_us(crate::perf::Sec::Audio),
        p.avg_us(crate::perf::Sec::Video),
        p.avg_us(crate::perf::Sec::Input),
        p.max_gap_us
    )?;
    w.write_str("time share(permille)/worst(us):")?;
    for k in 0..N_SEC {
        write!(w, " {} {}/{}", SEC_NAMES[k], p.share[k], p.worst_us[k])?;
    }
    write!(w, " other {}\r\nbusy ms hist:", p.share[N_SEC])?;
    for (i, &c) in p.busy_hist.iter().enumerate() {
        if c > 0 {
            write!(w, " {i}:{c}")?;
        }
    }
    w.write_str("\r\nvideo ms hist:")?;
    for (i, &c) in p.video_hist.iter().enumerate() {
        if c > 0 {
            write!(w, " {i}:{c}")?;
        }
    }
    write!(w, "\r\nsnd glitches {}:\r\n", p.n_glitch)?;
    for g in &p.glitches[..(p.n_glitch as usize).min(p.glitches.len())] {
        write!(
            w,
            "  t={} {} lat={} gap={}ms this-frame ms",
            g.t_ms,
            if g.under { "UNDER" } else { "OVER" },
            g.lat,
            g.gap_ms
        )?;
        for k in 0..=N_SEC {
            if g.ms[k] > 0 {
                write!(w, " {} {}", SEC_NAMES[k], g.ms[k])?;
            }
        }
        w.write_str("\r\n")?;
    }
    // 프레임 프로파일러 (P0, 시험판 전용 — `crate::prof`): 지난 1 초 구간별 프레임당 ms

    let v = &d.video;
    w.write_str("== VIDEO ==\r\n")?;
    write!(
        w,
        "mode {}x{} bgr={} edid {}x{} mm, image {}x{} at {},{}\r\n",
        v.w, v.h, v.bgr, v.mm_w, v.mm_h, v.img_w, v.img_h, v.x0, v.y0
    )?;
    write!(
        w,
        "screen update: Blt {}.{} ms, copy {}.{} ms (wc pages {}) -> {}\r\n",
        v.blt_us / 1000,
        v.blt_us % 1000 / 100,
        v.copy_us / 1000,
        v.copy_us % 1000 / 100,
        v.wc_pages,
        if v.direct { "copy" } else { "Blt" }
    )?;

    w.write_str("== EMU ==\r\n")?;
    write!(
        w,
        "machine {} [{}], VDP {}\r\n",
        d.machine_id, d.machine, d.vdp_kind
    )?;
    let m = d.media;
    fn or(s: &str) -> &str {
        if s.is_empty() { "-" } else { s }
    }
    write!(
        w,
        "cart {}  disk A {}  disk B {}  hard {}",
        or(m.cart(0)),
        or(m.disk_a()),
        or(m.disk_b()),
        or(m.hard())
    )?;
    let sa = m.old_special_a; // 슬롯 A 쪽 특수 카트리지 (kind)
    if sa == 76 {
        w.write_str("  Makoto (YM2608)")?;
    }
    if sa == 25 {
        w.write_str("  Music Module (NMS-1205)")?;
    }
    if sa == 62 {
        w.write_str("  Sony HBI-55")?;
    }
    if sa == 65 {
        w.write_str("  RS-232C (NMS1210)")?;
    }
    if sa == 75 {
        w.write_str("  Dual MSX PSG")?;
    }
    if crate::settings::is_scsi_special(sa) {
        write!(w, "  {}", crate::settings::scsi_name(sa))?;
    }
    if m.gfx9000 {
        w.write_str("  cart B Gfx9000 (V9990)")?;
    }
    if m.v9968 {
        w.write_str("  VDP V9968 + Geo3D (VdpKind setting, no slot)")?;
    }
    if m.fmtown {
        w.write_str("  FM Towns (YM2612 + RF5C68, no slot)")?;
    }
    w.write_str("\r\n")?;
    write!(
        w,
        "mixer master {}{}",
        d.mixer.master,
        if d.mixer.master_mute { " mute" } else { "" }
    )?;
    for (i, c) in Ch::ALL.iter().enumerate() {
        if d.present[i] {
            write!(
                w,
                "  {} {}{}",
                c.key(),
                d.mixer.vol[i],
                if d.mixer.mute[i] { " mute" } else { "" }
            )?;
        }
    }
    w.write_str("\r\n")?;

    w.write_str("== VDP ==\r\n")?;
    for (k, row) in d.vdp_reg.chunks(8).enumerate() {
        hex_row(w, "R", k * 8, row)?;
    }
    if !d.vdp_stat.is_empty() {
        hex_row(w, "S", 0, d.vdp_stat)?;
    }

    if let Some(g) = &d.g3 {
        w.write_str("== GEO3D ==\r\n")?;
        write!(
            w,
            "last RUN: skipped {} drawn {} culled {}, {}\r\n",
            g.skip,
            g.draw,
            g.cull,
            if g.busy { "running" } else { "idle" }
        )?;
    }
    if let Some(g) = &d.v9 {
        // 9.0.23 모드 번호 P1 P2 B0~B7
        const MODES: [&str; 10] = ["P1", "P2", "B0", "B1", "B2", "B3", "B4", "B5", "B6", "B7"];
        w.write_str("== V9990 ==\r\n")?;
        write!(
            w,
            "mode {} shown {} sysreset {} pending {:02X} screen {}\r\n",
            MODES.get(usize::from(g.mode)).unwrap_or(&"?"),
            g.shown,
            g.sysreset,
            g.pending,
            if g.on_screen { "V9990" } else { "VDP" }
        )?;
        for (k, row) in g.regs.chunks(16).enumerate() {
            hex_row(w, "R", k * 16, row)?;
        }
    }

    let s = d.snd;
    w.write_str("== SND ==\r\n")?;
    write!(
        w,
        "{} [{}] writes {} (dev {} Hz) under {} at {:?} over {} clip {} peak {} target {} est {}\r\n",
        d.snd_status,
        d.snd_codec,
        s.writes,
        d.snd_dev_hz,
        s.under,
        &s.under_at[..(s.under as usize).min(s.under_at.len())],
        s.over,
        s.clip,
        s.peak,
        s.target(),
        s.estimated
    )?;

    w.write_str("== USB ==\r\n")?;
    write!(w, "{}\r\n", d.usb)?;
    w.write_str("== KEYS ==\r\n")?;
    write!(w, "{}\r\n", d.keys)?;
    w.write_str("== STATE ==\r\n")?;
    if d.state_log.is_empty() {
        w.write_str("-\r\n")?;
    }
    for (msg, f, pc) in d.state_log {
        write!(w, "state: {msg} (machine frame {f}, pc {pc:04X})\r\n")?;
    }
    Ok(())
}

/// 바이트 버퍼에 쓰는 `Write` (넘치면 그 뒤는 버림 — 진단 글이 잘려도 앞부분은 남게)
pub struct Buf<'b> {
    pub b: &'b mut [u8],
    pub n: usize,
}

impl Write for Buf<'_> {
    fn write_str(&mut self, s: &str) -> Result {
        let room = self.b.len() - self.n;
        let k = s.len().min(room);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        if k < s.len() {
            Err(core::fmt::Error)
        } else {
            Ok(())
        }
    }
}

/// "기계"·"슬롯 배치" 구역: 기종 설정(config.ini)에서 칩·클럭·슬롯별 메모리 영역을 보인다 (9.0.23 시스템 보기의 배치 그림을 글로)
fn write_machine(p: &msx_core::profile::Profile<'_>, w: &mut dyn Write) -> Result {
    w.write_str("== MACHINE ==\r\n")?;
    write!(w, "id {}  {} {}\r\n", p.id, p.manufacturer, p.model)?;
    write!(
        w,
        "cpu Z80 {} Hz  vdp {} vram {} KiB  fdc {} drive(s)  cmos {} battery {}  key layout {}  board {}\r\n",
        p.z80_hz, p.vdp, p.vram_kib, p.fdc_count, p.cmos, p.cmos_battery, p.key_layout, p.board
    )?;
    w.write_str("== SLOTS ==\r\n")?;
    write!(
        w,
        "expanded (4 subslots): {} {} {} {}   external slots:",
        p.subslotted[0], p.subslotted[1], p.subslotted[2], p.subslotted[3]
    )?;
    for (i, name) in ["A", "B", "C", "D", "E"].iter().enumerate() {
        if p.ext_slot[i] >= 0 {
            write!(w, " {name}={}.{}", p.ext_slot[i], p.ext_ss[i])?;
        }
    }
    w.write_str("\r\n")?;
    for r in p.regions() {
        let (a, b) = (
            u32::from(r.start) * 0x2000,
            (u32::from(r.start) + u32::from(r.count)) * 0x2000 - 1,
        );
        let base = r.file.rsplit(['/', '\\']).next().unwrap_or("");
        write!(
            w,
            "slot {}-{}  {a:04X}-{b:04X}  {:?}",
            r.slot, r.sub, r.kind
        )?;
        if r.size_blocks > 0 {
            write!(w, " {} KiB", u32::from(r.size_blocks) * 8)?;
        }
        if !base.is_empty() {
            write!(w, "  {base}")?;
        }
        w.write_str("\r\n")?;
    }
    if !p.unsupported().is_empty() {
        w.write_str("unsupported device types:")?;
        for t in p.unsupported() {
            write!(w, " {t}")?;
        }
        w.write_str("\r\n")?;
    }
    Ok(())
}

/// 글의 줄들 (CRLF 기준, 화면 보기용)
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split("\r\n").filter(|l| !l.is_empty())
}


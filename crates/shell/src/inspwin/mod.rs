// made in Kim.T.W. 수정일 : 2026-12-30
//! "들여다보기" 창: 치트 찾기 · 되감기 · 화면 · 메모리 · 디버거 · 장면 시간표.
//! 여기는 상태와 키·마우스, 그림은 [`draw`]. MSX 를 돌리는 것은 껍데기가 부르는 [`Inspect::run_frame`] · [`Inspect::after_frame`].
//! 아무것도 안 켰으면 껍데기는 평소 길로만 돌고, 장면마다 "켜진 것이 있나" 한 번만 본다.

pub mod draw;

use msx_core::inspect::cheat::{Cheat, Cheats, Filter, Search};
use msx_core::inspect::debug::{Break, BreakKind, Debugger, Run, Stop};
use msx_core::inspect::disasm::disasm;
use msx_core::inspect::rewind::Rewind;
use msx_core::inspect::{ram, ram_mut, ram_off};
use msx_core::machine::Machine;
use msx_core::msx::Msx;
use msx_core::{capture, state};

pub type Mc<'a> = Machine<'a, Msx<'a, ()>>;

// PC 키 번호 (세트 1, 확장 키는 + 0x80)
pub mod scan {
    pub const ESC: u8 = 0x01;
    pub const BACKSPACE: u8 = 0x0E;
    pub const TAB: u8 = 0x0F;
    pub const ENTER: u8 = 0x1C;
    pub const SPACE: u8 = 0x39;
    pub const UP: u8 = 0xC8;
    pub const DOWN: u8 = 0xD0;
    pub const LEFT: u8 = 0xCB;
    pub const RIGHT: u8 = 0xCD;
    pub const PGUP: u8 = 0xC9;
    pub const PGDN: u8 = 0xD1;
    pub const HOME: u8 = 0xC7;
    pub const DEL: u8 = 0xD3;
    pub const F5: u8 = 0x3F;
    pub const F6: u8 = 0x40;
    pub const F7: u8 = 0x41;
    pub const F8: u8 = 0x42;
    pub const A: u8 = 0x1E;
    pub const B: u8 = 0x30;
    pub const C: u8 = 0x2E;
    pub const D: u8 = 0x20;
    pub const E: u8 = 0x12;
    pub const F: u8 = 0x21;
    pub const G: u8 = 0x22;
    pub const H: u8 = 0x23;
    pub const M: u8 = 0x32;
    pub const N: u8 = 0x31;
    pub const P: u8 = 0x19;
    pub const R: u8 = 0x13;
    pub const S: u8 = 0x1F;
    pub const U: u8 = 0x16;
    pub const V: u8 = 0x2F;
    pub const W: u8 = 0x11;
    pub const X: u8 = 0x2D;
    pub const LBRACKET: u8 = 0x1A;
    pub const RBRACKET: u8 = 0x1B;

    /// 16진 글쇠 (숫자 줄·숫자판·A~F)
    /// 이름에 칠 수 있는 글자 (영문·숫자·빈칸·빼기)
    pub fn letter(k: u8, shift: bool) -> Option<char> {
        const ROWS: [(u8, &str); 4] = [(0x02, "1234567890-"), (0x10, "qwertyuiop"), (0x1E, "asdfghjkl"), (0x2C, "zxcvbnm")];
        if k == SPACE {
            return Some(' ');
        }
        let c = ROWS.iter().find_map(|&(first, s)| s.as_bytes().get(usize::from(k.checked_sub(first)?)))?;
        Some(if shift { c.to_ascii_uppercase() as char } else { *c as char })
    }

    pub fn hex(k: u8) -> Option<u8> {
        Some(match k {
            0x02..=0x0A => k - 1,
            0x0B => 0,
            0x52 => 0,
            0x4F => 1,
            0x50 => 2,
            0x51 => 3,
            0x4B => 4,
            0x4C => 5,
            0x4D => 6,
            0x47 => 7,
            0x48 => 8,
            0x49 => 9,
            A => 10,
            B => 11,
            C => 12,
            D => 13,
            E => 14,
            F => 15,
            _ => return None,
        })
    }
}

/// 지금 기계의 상태 그림을 `out` 에. 돌려줌 = 길이
fn picture(m: &mut Mc<'_>, out: &mut [u8]) -> Option<usize> {
    let h = state::begin(out)?;
    Some(h + state::save_machine(m, out.get_mut(h..)?)?)
}

pub const TABS: usize = 6;
pub const TAB_CHEAT: usize = 0;
pub const TAB_REWIND: usize = 1;
pub const TAB_SCREEN: usize = 2;
pub const TAB_MEMORY: usize = 3;
pub const TAB_DEBUG: usize = 4;
pub const TAB_TIME: usize = 5;

/// 치트 이름 (무엇을 찾나)
pub const KINDS: usize = 6;

pub const THUMB_W: usize = 256;
pub const THUMB_H: usize = 212;
pub const THUMB_PX: usize = THUMB_W * THUMB_H;
/// 되감기 한 장 사이 (장면)
pub const REW_EVERY: u32 = 60;
/// VDP 그림 버퍼 크기 ([`capture::vdp_raw`])
pub const RAW: usize = (512 * 3 + 1) * 480;

/// 되감기 묶음 (켤 때 껍데기가 메모리를 잡아 줌)
pub struct Rew {
    pub store: Rewind<'static>,
    /// 지금 누르는 그림 · 되돌릴 때의 자리
    pub snap: &'static mut [u8],
    pub snap_len: usize,
    /// 작은 그림들 (RGB565), 장 수 = 길이 / [`THUMB_PX`]
    pub thumbs: &'static mut [u16],
    /// 담은 장의 번호 (= 때): 다음 번호
    pub next: u64,
    /// 번호 % 장 수 마다: (번호 + 1, 표시)
    pub tag: [(u64, u8); 600],
    wait: u32,
}

impl Rew {
    pub fn new(store: Rewind<'static>, snap: &'static mut [u8], thumbs: &'static mut [u16]) -> Self {
        Self { store, snap, snap_len: 0, thumbs, next: 0, tag: [(0, 0); 600], wait: 0 }
    }

    fn slots(&self) -> usize {
        (self.thumbs.len() / THUMB_PX).min(600)
    }

    /// 화면에서 고를 수 있는 가장 먼 장 (작은 그림이 남아 있는 것까지)
    pub fn depth(&self) -> usize {
        self.store.count().min(self.slots()).saturating_sub(1)
    }

    /// `k` 장 전의 (작은 그림, 몇 초 전, 표시)
    pub fn thumb(&self, k: usize) -> Option<(&[u16], u64, u8)> {
        let t = self.store.stamp(k)?;
        let i = (t % self.slots().max(1) as u64) as usize;
        let (n, mark) = *self.tag.get(i)?;
        (n == t + 1).then(|| (&self.thumbs[i * THUMB_PX..][..THUMB_PX], self.next.saturating_sub(t + 1), mark))
    }

    fn mark(&mut self, k: usize, bit: u8) {
        let slots = self.slots().max(1) as u64;
        if let Some(t) = self.store.stamp(k) {
            let e = &mut self.tag[(t % slots) as usize];
            if e.0 == t + 1 {
                e.1 ^= bit;
            }
        }
    }
}

/// 마우스로 누르는 자리
#[derive(Clone, Copy, Default)]
pub struct Hit {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
    pub act: u32,
}

pub const HIT_MAX: usize = 420;

/// 누름 번호: 갈래(윗 16비트) + 값
pub mod act {
    pub const TAB: u32 = 1 << 16;
    /// 글쇠 하나를 누른 것처럼 (값 = 키 번호, +0x100 = Shift)
    pub const KEY: u32 = 2 << 16;
    pub const KIND: u32 = 3 << 16;
    pub const ROW: u32 = 4 << 16;
    pub const CELL: u32 = 5 << 16;
    pub const CODE: u32 = 6 << 16;
    pub const SPRITE: u32 = 7 << 16;
    pub const PALETTE: u32 = 8 << 16;
    pub const FILM: u32 = 9 << 16;
    pub const CLOSE: u32 = 10 << 16;
}

/// 키를 받은 뒤 껍데기가 할 일
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Stay,
    Close,
    /// 되감기를 처음 켰다: 메모리를 잡아 [`Inspect::rew`] 에 넣어 달라
    NeedRewind,
    /// 되감기에서 고른 순간을 상태 파일로
    SaveState,
    /// 되감기에서 고른 순간의 화면을 그림 파일로
    SavePicture,
}

/// 되감기 탭 아래 알림 글
pub type Note = crate::toolwin::Txt<64>;

type Pal = [[u8; 3]; 16];

pub struct Inspect {
    pub tab: usize,
    // ---- 치트
    pub(crate) search: Search<'static>,
    pub(crate) kind: usize,
    /// 지금 치고 있는 숫자
    pub(crate) num: u32,
    pub(crate) num_n: u32,
    /// 고른 줄: 후보들 다음에 저장 목록
    pub(crate) row: usize,
    pub cheats: Cheats,
    /// 치트 목록이 바뀜 (껍데기가 파일로)
    pub dirty: bool,
    /// 처음 후보 수 (줄어드는 막대)
    pub(crate) first_count: usize,
    /// 이름을 치는 중인 저장 줄: (번호, 글, 길이)
    pub(crate) naming: Option<(usize, [u8; 24], usize)>,
    // ---- 메모리
    /// 0 = CPU 가 보는 자리, 1 = RAM 전부, 2 = VRAM
    pub(crate) src: u8,
    pub(crate) at: u32,
    pub(crate) top: u32,
    pub(crate) prev: [u8; 256],
    pub(crate) heat: [u8; 256],
    pub(crate) prev_key: (u8, u32),
    /// 바이트 앞 반을 침 · 주소 치는 중 (값, 자릿수)
    nib: Option<u8>,
    pub(crate) goto: Option<(u32, u8)>,
    // ---- 디버거
    pub dbg: &'static mut Debugger,
    frame_snap: &'static mut [u8],
    frame_snap_len: usize,
    pub(crate) sel: usize,
    /// 고른 줄이 따라간 마지막 실행 위치
    pub(crate) sel_pc: Option<u16>,
    /// 지금 보이는 명령 주소들
    pub(crate) code: [u16; 18],
    // ---- 화면
    pub(crate) spr: usize,
    pub(crate) pal: usize,
    /// (원래 색, 바꿔 본 색)
    pal_saved: Option<(Pal, Pal)>,
    // ---- 되감기
    pub rew: Option<Rew>,
    pub(crate) rsel: usize,
    pub(crate) rew_on: bool,
    pub note: Note,
    // ---- 함께
    /// MSX 를 멈춰 둠 (디버거가 멈췄거나 되감기를 고르는 중)
    pub stopped: bool,
    /// 창이 닫힌 사이 멈춤 조건에 걸림: 껍데기가 창을 열어 달라
    pub want_open: bool,
    pub(crate) raw: &'static mut [u8],
    pub(crate) hits: [Hit; HIT_MAX],
    pub(crate) nhits: usize,
}

impl Inspect {
    /// 버퍼는 껍데기가 잡아 준다: `prev`·`cand` = 치트 찾기 (RAM 크기와 그 64 분의 1), `frame_snap` = 상태 저장 그림 하나, `raw` = [`RAW`]
    pub fn new(prev: &'static mut [u8], cand: &'static mut [u64], dbg: &'static mut Debugger, frame_snap: &'static mut [u8], raw: &'static mut [u8]) -> Self {
        dbg.clear();
        Self {
            tab: 0,
            search: Search::new(prev, cand),
            kind: 0,
            num: 0,
            num_n: 0,
            row: 0,
            cheats: Cheats::new(),
            dirty: false,
            first_count: 0,
            naming: None,
            src: 0,
            at: 0xC000,
            top: 0xC000,
            prev: [0; 256],
            heat: [0; 256],
            prev_key: (255, 0),
            nib: None,
            goto: None,
            dbg,
            frame_snap,
            frame_snap_len: 0,
            sel: 0,
            sel_pc: None,
            code: [0; 18],
            spr: 0,
            pal: 1,
            pal_saved: None,
            rew: None,
            rsel: 0,
            rew_on: false,
            note: Note::default(),
            stopped: false,
            want_open: false,
            raw,
            hits: [Hit::default(); HIT_MAX],
            nhits: 0,
        }
    }

    /// 한 장면 그림 자리가 `size` 바이트의 상태를 담을 수 있는가
    pub fn fits(&self, size: usize) -> bool {
        size + 64 <= self.frame_snap.len()
    }

    /// 더 큰 자리로 바꿈. 되감기 메모리도 놓아 다음에 켤 때 새 크기로 잡는다
    pub fn set_snap(&mut self, snap: &'static mut [u8]) {
        self.frame_snap = snap;
        self.frame_snap_len = 0;
        self.rew = None;
        self.rew_on = false;
    }

    /// 다른 게임·기종으로 바뀜: 찾던 것과 조건을 비움
    pub fn forget(&mut self) {
        self.search.reset();
        self.cheats = Cheats::new();
        self.dirty = false;
        self.dbg.clear();
        self.frame_snap_len = 0;
        self.stopped = false;
        if let Some(r) = self.rew.as_mut() {
            r.store.clear();
        }
    }

    /// 디버거 길로 돌아야 하나 (아니면 평소 길 — 더해지는 것 없음)
    pub fn debugging(&self) -> bool {
        self.dbg.armed() || self.dbg.hunting() || self.dbg.pos.mid || self.dbg.record || self.dbg.watch.is_some() || self.dbg.run != Run::Free
    }

    /// 장면 끝에 할 일이 있나
    pub fn after_needed(&self) -> bool {
        self.rew_on || self.cheats.holding()
    }

    /// 디버거 길로 한 장면. 멈추면 `stopped`
    pub fn run_frame(&mut self, m: &mut Mc<'_>) {
        if !self.dbg.pos.mid {
            self.snap_frame(m);
        }
        if !m.run_frame_dbg(self.dbg) {
            self.stopped = true;
            if matches!(self.dbg.stop, Some(Stop::Break { .. } | Stop::Moved)) {
                self.want_open = true;
            }
        }
    }

    /// 장면 처음의 그림 (한 줄 뒤로)
    fn snap_frame(&mut self, m: &mut Mc<'_>) {
        self.frame_snap_len = picture(m, self.frame_snap).unwrap_or(0);
    }

    /// 장면 끝: 고정한 값 다시 쓰기, 되감기에 담기 시작
    pub fn after_frame(&mut self, m: &mut Mc<'_>) {
        if self.cheats.holding() {
            self.cheats.apply(ram_mut(m));
        }
        if !self.rew_on || self.dbg.pos.mid {
            return;
        }
        let Some(r) = self.rew.as_mut() else { return };
        r.wait += 1;
        if r.wait < REW_EVERY || r.store.busy() || r.slots() == 0 {
            return;
        }
        r.wait = 0;
        let Some(n) = picture(m, r.snap) else { return };
        r.snap_len = n;
        let t = r.next;
        r.next += 1;
        if !r.store.begin(&r.snap[..n], t) {
            return;
        }
        let i = (t % r.slots() as u64) as usize;
        r.tag[i] = (t + 1, 0);
        let thumb = &mut r.thumbs[i * THUMB_PX..][..THUMB_PX];
        thumb.fill(0);
        if let Some((w, h)) = capture::vdp_raw(&m.dev.video.vdp, m.dev.video.vdp.lines, self.raw) {
            let row = w as usize * 3 + 1;
            for y in 0..(h as usize / 2).min(THUMB_H) {
                let line = &self.raw[y * 2 * row + 1..][..w as usize * 3];
                for x in 0..THUMB_W {
                    // 옆 두 점을 섞음 (512 폭 글자의 세로 획이 안 빠지게)
                    let p = &line[x * 2 * 3..][..6];
                    let mix = |k: usize| ((u16::from(p[k]) + u16::from(p[k + 3])) / 2) as u8;
                    thumb[y * THUMB_W + x] = u16::from(mix(0) >> 3) << 11 | u16::from(mix(1) >> 2) << 5 | u16::from(mix(2) >> 3);
                }
            }
        }
    }

    /// 되감기 누르기의 남은 일 (껍데기가 다른 코어나 조각으로)
    pub fn rewind_job(&mut self) -> Option<(&mut Rewind<'static>, &[u8])> {
        let r = self.rew.as_mut()?;
        if !r.store.busy() {
            return None;
        }
        Some((&mut r.store, &r.snap[..r.snap_len]))
    }

    /// 창을 열 때
    pub fn open(&mut self) {
        self.naming = None;
        self.note = Note::default();
        if matches!(self.dbg.stop, Some(Stop::Break { .. } | Stop::Moved)) && self.stopped {
            self.tab = TAB_DEBUG;
        }
        self.want_open = false;
        self.rsel = 0;
        self.prev_key = (255, 0);
        self.dbg.record = self.tab == TAB_TIME;
    }

    /// 창을 닫을 때: 멈춤을 풀고 화면 바꿔 본 것을 되돌림
    pub fn close(&mut self, m: &mut Mc<'_>) {
        self.stopped = false;
        self.dbg.run = Run::Free;
        self.dbg.skip = true;
        self.dbg.record = false;
        if self.tab != TAB_DEBUG && !self.dbg.armed() {
            self.dbg.watch = None;
        }
        self.restore_screen(m);
    }

    fn restore_screen(&mut self, m: &mut Mc<'_>) {
        if let Some((p, seen)) = self.pal_saved.take() {
            // 바꿔 본 색만 되돌린다. 그 사이 게임이 새로 정한 색은 그대로
            for (k, c) in m.dev.video.vdp.palette.iter_mut().enumerate() {
                if *c == seen[k] {
                    *c = p[k];
                }
            }
        }
        m.dev.video.vdp.spr_hide = false;
        m.dev.video.vdp.spr_mask = 0;
    }

    fn set_tab(&mut self, t: usize, m: &mut Mc<'_>) {
        if self.tab == TAB_SCREEN && t != TAB_SCREEN {
            self.restore_screen(m);
        }
        if self.tab == TAB_REWIND && t != TAB_REWIND && self.rsel != 0 {
            self.stopped = false;
        }
        self.tab = t;
        self.row = 0;
        self.goto = None;
        self.nib = None;
        self.naming = None;
        self.note = Note::default();
        self.rsel = 0;
        self.dbg.record = t == TAB_TIME;
        if t == TAB_MEMORY {
            self.prev_key = (255, 0);
        }
    }

    /// 마우스 왼쪽 단추를 새로 누름
    pub fn click(&mut self, x: u32, y: u32, m: &mut Mc<'_>) -> Flow {
        let Some(h) = self.hits[..self.nhits].iter().rev().find(|h| x >= h.x && x < h.x + h.w && y >= h.y && y < h.y + h.h).copied() else {
            return Flow::Stay;
        };
        let v = (h.act & 0xFFFF) as usize;
        match h.act & 0xFFFF_0000 {
            act::TAB => self.set_tab(v.min(TABS - 1), m),
            act::KEY => return self.key((v & 0xFF) as u8, v & 0x100 != 0, m),
            act::KIND => self.kind = v.min(KINDS - 1),
            act::ROW => {
                if self.row == v {
                    return self.key(scan::ENTER, false, m);
                }
                self.row = v;
            }
            act::CELL => {
                self.at = self.top + v as u32;
                self.nib = None;
            }
            act::CODE => self.sel = v,
            act::SPRITE => self.spr = v.min(31),
            act::PALETTE => self.pal = v & 15,
            act::FILM => {
                self.rsel = v;
                self.stopped = v != 0 || self.stopped;
            }
            act::CLOSE => return Flow::Close,
            _ => {}
        }
        Flow::Stay
    }

    /// 휠
    pub fn wheel(&mut self, lines: i32, m: &mut Mc<'_>) {
        let k = if lines > 0 { scan::UP } else { scan::DOWN };
        for _ in 0..lines.unsigned_abs().min(8) {
            let _ = self.key(k, false, m);
        }
    }

    pub fn key(&mut self, k: u8, shift: bool, m: &mut Mc<'_>) -> Flow {
        if self.naming.is_some() {
            self.key_name(k, shift);
            return Flow::Stay;
        }
        self.note = Note::default();
        match k {
            scan::ESC => {
                if self.goto.take().is_some() || core::mem::take(&mut self.num_n) != 0 {
                    self.num = 0;
                    return Flow::Stay;
                }
                return Flow::Close;
            }
            scan::TAB => {
                let t = if shift { (self.tab + TABS - 1) % TABS } else { (self.tab + 1) % TABS };
                self.set_tab(t, m);
                return Flow::Stay;
            }
            _ => {}
        }
        match self.tab {
            TAB_CHEAT => self.key_cheat(k, m),
            TAB_REWIND => return self.key_rewind(k, m),
            TAB_SCREEN => self.key_screen(k, m),
            TAB_MEMORY => self.key_memory(k, m),
            TAB_DEBUG => self.key_debug(k, shift, m),
            _ => {
                if k == scan::SPACE {
                    self.stopped = !self.stopped;
                }
            }
        }
        Flow::Stay
    }

    // ---- 치트 찾기

    /// 저장한 값의 이름 치기: Enter 정함, Esc 그만
    fn key_name(&mut self, k: u8, shift: bool) {
        let Some((i, mut text, mut n)) = self.naming.take() else { return };
        match k {
            scan::ESC => return,
            scan::ENTER => {
                if let Some(ch) = self.cheats.list[..self.cheats.n].get_mut(i) {
                    let s = core::str::from_utf8(&text[..n]).unwrap_or("").trim();
                    if !s.is_empty() {
                        ch.set_name(s);
                        self.dirty = true;
                    }
                }
                return;
            }
            scan::BACKSPACE => {
                // 한글 이름(미리 고른 것)은 한 글자씩
                n = core::str::from_utf8(&text[..n]).ok().and_then(|s| s.char_indices().next_back()).map_or(0, |(at, _)| at);
            }
            _ => {
                if let Some(c) = scan::letter(k, shift)
                    && n < text.len()
                {
                    text[n] = c as u8;
                    n += 1;
                }
            }
        }
        self.naming = Some((i, text, n));
    }

    /// 화면에 보이는 후보 (많으면 안 보임)
    pub(crate) fn shown(&self, out: &mut [u32; 8]) -> usize {
        if self.search.steps() == 0 || self.search.count() > 200 {
            0
        } else {
            self.search.list(out)
        }
    }

    fn filter(&mut self, f: Filter, m: &Mc<'_>) {
        let first = self.search.steps() == 0;
        self.search.step(ram(m), f);
        if first {
            self.first_count = ram(m).len();
        }
        self.row = 0;
        (self.num, self.num_n) = (0, 0);
    }

    fn key_cheat(&mut self, k: u8, m: &mut Mc<'_>) {
        let mut c = [0u32; 8];
        let nc = self.shown(&mut c);
        let total = nc + self.cheats.n;
        let saved = self.row.checked_sub(nc).filter(|&i| i < self.cheats.n);
        match k {
            _ if scan::hex(k).is_some_and(|d| d < 10) => {
                if self.num_n < 3 {
                    let v = self.num * 10 + u32::from(scan::hex(k).unwrap_or(0));
                    if v <= 255 {
                        (self.num, self.num_n) = (v, self.num_n + 1);
                    }
                }
            }
            scan::BACKSPACE => {
                self.num /= 10;
                self.num_n = self.num_n.saturating_sub(1);
            }
            scan::ENTER => {
                if self.num_n > 0 {
                    self.filter(Filter::Is(self.num as u8), m);
                } else if self.row < nc {
                    let off = c[self.row];
                    let value = ram(m).get(off as usize).copied().unwrap_or(0);
                    let mut ch = Cheat { off, value, hold: false, name: [0; 24] };
                    ch.set_name(draw::kind_name(self.kind));
                    if let Some(i) = self.cheats.add(ch) {
                        self.row = nc + i;
                        self.dirty = true;
                    }
                } else if let Some(i) = saved {
                    self.cheats.list[i].hold ^= true;
                    self.dirty = true;
                }
            }
            scan::SPACE => {
                if let Some(i) = saved {
                    self.cheats.list[i].hold ^= true;
                    self.dirty = true;
                }
            }
            scan::U => self.filter(Filter::Up, m),
            scan::D => self.filter(Filter::Down, m),
            scan::S => self.filter(Filter::Same, m),
            scan::C => self.filter(Filter::Changed, m),
            scan::N => {
                if let Some(i) = saved {
                    let s = self.cheats.list[i].name();
                    let mut text = [0u8; 24];
                    text[..s.len()].copy_from_slice(s.as_bytes());
                    self.naming = Some((i, text, s.len()));
                }
            }
            scan::R => {
                self.search.reset();
                (self.row, self.num, self.num_n) = (0, 0, 0);
            }
            scan::UP => self.row = self.row.saturating_sub(1),
            scan::DOWN => self.row = (self.row + 1).min(total.saturating_sub(1)),
            scan::LEFT => self.kind = (self.kind + KINDS - 1) % KINDS,
            scan::RIGHT => self.kind = (self.kind + 1) % KINDS,
            scan::LBRACKET | scan::RBRACKET => {
                let up = k == scan::RBRACKET;
                if let Some(i) = saved {
                    let ch = &mut self.cheats.list[i];
                    // 고정해 두지 않은 것은 지금 값에서
                    let cur = if ch.hold { ch.value } else { ram(m).get(ch.off as usize).copied().unwrap_or(ch.value) };
                    ch.value = if up { cur.wrapping_add(1) } else { cur.wrapping_sub(1) };
                    if let Some(b) = ram_mut(m).get_mut(ch.off as usize) {
                        *b = ch.value;
                    }
                    self.dirty = true;
                } else if self.row < nc
                    && let Some(b) = ram_mut(m).get_mut(c[self.row] as usize)
                {
                    // 후보를 하나씩 바꿔 보기
                    *b = if up { b.wrapping_add(1) } else { b.wrapping_sub(1) };
                }
            }
            scan::DEL => {
                if let Some(i) = saved {
                    self.cheats.remove(i);
                    self.row = self.row.saturating_sub(1);
                    self.dirty = true;
                }
            }
            _ => {}
        }
    }

    // ---- 되감기

    fn key_rewind(&mut self, k: u8, m: &mut Mc<'_>) -> Flow {
        let depth = self.rew.as_ref().map_or(0, Rew::depth);
        match k {
            scan::SPACE => {
                self.rew_on = !self.rew_on;
                // 디버거가 멈춰 둔 채로 켜면 담을 것이 없다: 다시 돌린다
                if self.rew_on && self.stopped {
                    self.resume(Run::Free);
                }
                if self.rew_on && self.rew.is_none() {
                    return Flow::NeedRewind;
                }
                if !self.rew_on {
                    self.stopped = false;
                    self.rsel = 0;
                }
            }
            scan::LEFT => {
                self.rsel = (self.rsel + 1).min(depth);
                self.stopped = self.rsel != 0;
            }
            scan::RIGHT => {
                self.rsel = self.rsel.saturating_sub(1);
                self.stopped = self.rsel != 0;
            }
            scan::PGUP => {
                self.rsel = (self.rsel + 10).min(depth);
                self.stopped = self.rsel != 0;
            }
            scan::PGDN => {
                self.rsel = self.rsel.saturating_sub(10);
                self.stopped = self.rsel != 0;
            }
            scan::UP | scan::DOWN => {
                // 표시한 장으로 건너뜀
                if let Some(r) = self.rew.as_ref() {
                    let marked = |j: usize| r.thumb(j).is_some_and(|t| t.2 & 1 != 0);
                    let found = if k == scan::UP { (self.rsel + 1..=depth).find(|&j| marked(j)) } else { (0..self.rsel).rev().find(|&j| marked(j)) };
                    if let Some(j) = found {
                        self.rsel = j;
                        self.stopped = j != 0;
                    }
                }
            }
            scan::M => {
                if let Some(r) = self.rew.as_mut() {
                    r.mark(self.rsel, 1);
                }
            }
            scan::S => return Flow::SaveState,
            scan::P => return Flow::SavePicture,
            scan::ENTER => {
                if self.rsel != 0
                    && let Some(r) = self.rew.as_mut()
                    && {
                        // 누르던 한 장을 마저 끝낸다 (멈춘 동안은 아무도 안 이어 해서 Enter 가 영영 안 먹었음)
                        r.store.step(&r.snap[..r.snap_len], usize::MAX);
                        !r.store.busy()
                    }
                    && let Some(n) = r.store.rewind_to(self.rsel, r.snap)
                    && state::load_machine(m, &r.snap[..n]).is_ok()
                {
                    r.next = r.store.stamp(0).map_or(0, |t| t + 1);
                    r.wait = 0;
                    self.rsel = 0;
                    self.stopped = false;
                    self.dbg.pos = Default::default();
                    return Flow::Close;
                }
            }
            _ => {}
        }
        Flow::Stay
    }

    /// 되감기에서 고른 순간의 기계를 잠깐 되살려 `f` 를 하고 지금으로 돌아온다. 못 되살리면 `None`
    pub fn with_past<R>(&mut self, m: &mut Mc<'_>, f: impl FnOnce(&mut Mc<'_>) -> R) -> Option<R> {
        if self.rsel == 0 {
            return Some(f(m));
        }
        let r = self.rew.as_mut()?;
        r.store.step(&r.snap[..r.snap_len], usize::MAX);
        let past = r.store.get(self.rsel, r.snap)?;
        self.frame_snap_len = 0;
        let now = picture(m, self.frame_snap)?;
        let loaded = state::load_machine(m, &r.snap[..past]).is_ok();
        let out = loaded.then(|| f(m));
        let back = state::load_machine(m, &self.frame_snap[..now]).is_ok();
        out.filter(|_| back)
    }

    // ---- 화면

    fn key_screen(&mut self, k: u8, m: &mut Mc<'_>) {
        if k == scan::W {
            // 누가 움직이나: 고른 스프라이트의 자리를 화면에 옮기는 명령을 찾는다
            let t = draw::sprite_table(&m.dev.video.vdp);
            self.dbg.hunt((t.sat + self.spr as u32 * 4) & m.dev.video.vdp.vram_mask);
            self.set_tab(TAB_DEBUG, m);
            self.resume(Run::Free);
            return;
        }
        let vdp = &mut m.dev.video.vdp;
        match k {
            scan::UP => self.spr = self.spr.saturating_sub(1),
            scan::DOWN => self.spr = (self.spr + 1).min(31),
            scan::LEFT => self.pal = (self.pal + 15) % 16,
            scan::RIGHT => self.pal = (self.pal + 1) % 16,
            scan::H => vdp.spr_hide ^= true,
            scan::ENTER => vdp.spr_mask ^= 1 << self.spr,
            scan::LBRACKET | scan::RBRACKET | scan::V => {
                // 팔레트 바꿔 보기: [ ] 밝기, V 색 돌리기. 창을 닫거나 Home 이면 원래대로
                let old = vdp.palette;
                let saved = self.pal_saved.get_or_insert((old, old));
                let c = &mut vdp.palette[self.pal];
                match k {
                    scan::V => *c = [c[2], c[0], c[1]],
                    scan::RBRACKET => *c = c.map(|v| v.saturating_add(36)),
                    _ => *c = c.map(|v| v.saturating_sub(36)),
                }
                if saved.1[self.pal] != old[self.pal] {
                    saved.0[self.pal] = old[self.pal]; // 게임이 그 사이 바꾼 색이 이제 원래 색
                }
                saved.1[self.pal] = *c;
            }
            scan::HOME => self.restore_screen(m),
            scan::SPACE => self.stopped = !self.stopped,
            _ => {}
        }
        // 멈춰 둔 채로 숨기면 한 장면을 돌려야 그림에 보인다
        if matches!(k, scan::H | scan::ENTER) && self.stopped && !self.dbg.pos.mid {
            m.run_frame();
        }
    }

    // ---- 메모리

    pub(crate) fn mem_len(&self, m: &Mc<'_>) -> u32 {
        match self.src {
            0 => 0x1_0000,
            1 => ram(m).len() as u32,
            _ => m.dev.video.vdp.vram_mask + 1,
        }
    }

    pub(crate) fn mem_get(&self, m: &Mc<'_>, at: u32) -> u8 {
        let vdp = &m.dev.video.vdp;
        match self.src {
            0 => m.peek(at as u16),
            1 => ram(m).get(at as usize).copied().unwrap_or(0),
            _ => {
                let a = (at & vdp.vram_mask) as usize;
                vdp.vram.get(a).or_else(|| vdp.vram_x.get(a.wrapping_sub(vdp.vram.len()))).copied().unwrap_or(0)
            }
        }
    }

    /// 고른 바이트의 RAM 자리 (고정·기록에)
    pub(crate) fn cur_off(&self, m: &Mc<'_>) -> Option<u32> {
        match self.src {
            0 => ram_off(m, self.at as u16),
            1 => Some(self.at),
            _ => None,
        }
    }

    fn mem_set(&mut self, m: &mut Mc<'_>, v: u8) {
        if self.src == 2 {
            let vdp = &mut m.dev.video.vdp;
            let a = (self.at & vdp.vram_mask) as usize;
            let n = vdp.vram.len();
            if let Some(b) = if a < n { vdp.vram.get_mut(a) } else { vdp.vram_x.get_mut(a - n) } {
                *b = v;
            }
        } else if let Some(off) = self.cur_off(m) {
            if let Some(b) = ram_mut(m).get_mut(off as usize) {
                *b = v;
            }
            if let Some(i) = self.cheats.find(off) {
                self.cheats.list[i].value = v;
                self.dirty = true;
            }
        }
    }

    /// 고른 자리의 CPU 주소 (멈춤·감시는 CPU 주소로)
    pub(crate) fn cur_addr(&self, m: &Mc<'_>) -> Option<u16> {
        match self.src {
            0 => Some(self.at as u16),
            1 => msx_core::inspect::ram_addr(m, self.at),
            _ => None,
        }
    }

    fn key_memory(&mut self, k: u8, m: &mut Mc<'_>) {
        let len = self.mem_len(m);
        if let Some((v, n)) = self.goto {
            match k {
                _ if scan::hex(k).is_some() && n < 6 => self.goto = Some((v << 4 | u32::from(scan::hex(k).unwrap_or(0)), n + 1)),
                scan::BACKSPACE => self.goto = Some((v >> 4, n.saturating_sub(1))),
                scan::ENTER => {
                    self.at = v.min(len - 1);
                    self.top = self.at & !15;
                    self.goto = None;
                }
                _ => {}
            }
            return;
        }
        let mut at = self.at as i64;
        match k {
            _ if scan::hex(k).is_some() => {
                let d = scan::hex(k).unwrap_or(0);
                match self.nib.take() {
                    None => self.nib = Some(d),
                    Some(h) => {
                        self.mem_set(m, h << 4 | d);
                        at += 1;
                    }
                }
            }
            scan::UP => at -= 16,
            scan::DOWN => at += 16,
            scan::LEFT => at -= 1,
            scan::RIGHT => at += 1,
            scan::PGUP => at -= 256,
            scan::PGDN => at += 256,
            scan::G => self.goto = Some((0, 0)),
            scan::V => {
                self.src = (self.src + 1) % 3;
                at = if self.src == 0 { 0xC000 } else { 0 };
                self.top = at as u32;
            }
            scan::H => {
                if let Some(off) = self.cur_off(m) {
                    match self.cheats.find(off) {
                        Some(i) if self.cheats.list[i].hold => self.cheats.list[i].hold = false,
                        _ => {
                            let mut c = self.cheats.find(off).map_or(Cheat::default(), |i| self.cheats.list[i]);
                            (c.off, c.value, c.hold) = (off, self.mem_get(m, self.at), true);
                            if c.name[0] == 0 {
                                c.set_name(draw::kind_name(KINDS - 1));
                            }
                            self.cheats.add(c);
                        }
                    }
                    self.dirty = true;
                }
            }
            scan::W => {
                // 누가 바꾸나 지켜보기
                let a = self.cur_addr(m);
                self.dbg.watch = if self.dbg.watch == a { None } else { a };
                self.dbg.writer = None;
            }
            scan::X => {
                // 바뀌면 멈추기
                if let Some(a) = self.cur_addr(m) {
                    self.toggle_break(BreakKind::Write, a);
                }
            }
            _ => return,
        }
        if scan::hex(k).is_none() {
            self.nib = None;
        }
        let at = at.clamp(0, i64::from(len) - 1) as u32;
        self.at = at;
        if at < self.top {
            self.top = at & !15;
        } else if at >= self.top + 256 {
            self.top = (at & !15) - 240;
        }
    }

    // ---- 디버거

    fn toggle_break(&mut self, kind: BreakKind, at: u16) {
        if let Some(i) = self.dbg.breaks.iter().position(|b| b.on && b.at == at && b.kind == kind) {
            self.dbg.breaks[i].on = false;
        } else {
            self.dbg.add(Break { kind, at, value: None, on: true });
        }
    }

    /// 지금 PC 둘레의 명령 주소: 지나온 것 6 줄 + 앞으로 12 줄
    pub(crate) fn fill_code(&mut self, m: &Mc<'_>) {
        let pc = m.cpu.pc;
        let mut n = 0;
        // 지나온 길 가운데 pc 가 아닌 것, 오래된 것부터
        let mut back = [0u16; 6];
        let mut nb = 0;
        let mut j = 0;
        while nb < back.len()
            && let Some(a) = self.dbg.trail_at(j)
        {
            if a != pc && !back[..nb].contains(&a) {
                back[nb] = a;
                nb += 1;
            }
            j += 1;
        }
        for i in (0..nb).rev() {
            self.code[n] = back[i];
            n += 1;
        }
        let mut a = pc;
        while n < self.code.len() {
            self.code[n] = a;
            n += 1;
            a = a.wrapping_add(u16::from(disasm(a, m.cpu.r800, &|x| m.peek(x)).len));
        }
    }

    /// 창 안에서 바로 감 (한 줄·한 장면 — 금방 끝나는 것)
    fn go(&mut self, run: Run, m: &mut Mc<'_>) {
        self.dbg.run = run;
        self.dbg.skip = true;
        for _ in 0..3 {
            if !self.dbg.pos.mid {
                self.snap_frame(m);
            }
            if !m.run_frame_dbg(self.dbg) || run == Run::Free {
                break;
            }
        }
        self.stopped = true;
    }

    /// 실시간으로 돌리며 기다림 (부름 건너·끝까지·계속)
    fn resume(&mut self, run: Run) {
        self.dbg.run = run;
        self.dbg.skip = true;
        self.dbg.stop = None;
        self.stopped = false;
    }

    fn key_debug(&mut self, k: u8, shift: bool, m: &mut Mc<'_>) {
        match k {
            scan::F5 => {
                if self.stopped {
                    self.resume(Run::Free);
                } else {
                    self.stopped = true;
                    self.dbg.stop_hunt();
                    self.dbg.run = Run::Free;
                    self.dbg.stop = None;
                }
            }
            scan::F7 if shift => self.back(m),
            scan::F7 => self.go(Run::Count(1), m),
            scan::F8 if shift => {
                let sp = self.dbg.ncalls.checked_sub(1).map_or(m.cpu.sp, |i| self.dbg.calls[i].sp);
                self.resume(Run::Out { sp });
            }
            scan::F8 => {
                let i = disasm(m.cpu.pc, m.cpu.r800, &|x| m.peek(x));
                let t = i.text.as_str();
                let over = ["CALL", "RST", "LDIR", "LDDR", "CPIR", "CPDR", "OTIR", "OTDR", "INIR", "INDR", "HALT"].iter().any(|p| t.starts_with(p));
                if over {
                    self.resume(Run::Until { pc: m.cpu.pc.wrapping_add(u16::from(i.len)), sp: m.cpu.sp });
                } else {
                    self.go(Run::Count(1), m);
                }
            }
            scan::F6 => {
                self.go(Run::Free, m);
            }
            scan::UP => self.sel = self.sel.saturating_sub(1),
            scan::DOWN => self.sel = (self.sel + 1).min(self.code.len() - 1),
            scan::ENTER => {
                let a = self.code[self.sel];
                self.resume(Run::Until { pc: a, sp: 0 });
            }
            scan::B => {
                let a = self.code[self.sel];
                self.toggle_break(BreakKind::Exec, a);
            }
            scan::DEL => {
                self.dbg.stop_hunt();
                for b in &mut self.dbg.breaks {
                    b.on = false;
                }
            }
            _ => {}
        }
    }

    /// 한 줄 뒤로: 장면 처음 그림에서 하나 덜 다시 감
    fn back(&mut self, m: &mut Mc<'_>) {
        let done = self.dbg.pos.done;
        if !self.stopped || self.frame_snap_len == 0 || !self.dbg.pos.mid || done == 0 {
            return;
        }
        if state::load_machine(m, &self.frame_snap[..self.frame_snap_len]).is_err() {
            return;
        }
        let breaks = self.dbg.breaks;
        for b in &mut self.dbg.breaks {
            b.on = false;
        }
        self.dbg.pos = Default::default();
        (self.dbg.ncalls, self.dbg.trail_n) = (0, 0);
        if done > 1 {
            self.dbg.run = Run::Count(done - 1);
            let _ = m.run_frame_dbg(self.dbg);
        }
        self.dbg.breaks = breaks;
        self.dbg.run = Run::Free;
        self.dbg.stop = Some(Stop::Step);
        self.dbg.skip = true;
    }
}

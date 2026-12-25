// made in Kim.T.W. 수정일 : 2026-12-25
//! 세부 믹서 — 지금 기종·카트리지에 있는 음원 칩의 소리 줄마다 음량·끄기·혼자 듣기, 파형·음이름.
//!
//! 실제로 곱하는 값은 칩 안([`msx_audio::lines::Lines`])에 있고, 남기는 값(음량·끄기)은 [`LineCfg`] — 설정 파일에 저장되어
//! 리셋·재부팅·카트리지 다시 꽂기 뒤에도 [`Msx::lines_apply`] 가 다시 넣는다. 혼자 듣기는 남기지 않는다.
//! 상태 파일(.sta)에는 넣지 않는다. 창이 닫혀 있으면([`Msx::line_watch`] `None`) 파형을 모으지 않는다.
//! 안의 소프트웨어 MIDI 음원은 음원 속에서 섞이므로 [`LineMidi`] 가 음원에 가는 바이트를 고친다 (끄기 = Note On 세기 0, 음량 = CC7).

use super::*;
pub use msx_audio::lines::{FULL, Note, Voice, WAVE};
use msx_audio::lines::{LineStore, Lines, NOBODY};

const MIDI_N: usize = crate::mididev::MIDI_DEV_MAX;

/// 칩(세부 믹서의 탭). 숫자는 카트리지 자리·장치 번호
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineChip {
    /// 본체 PSG
    Psg,
    /// Dual MSX PSG 카트리지
    DualPsg,
    /// 카트리지 안 보조 PSG (Yamanooto·MFR SCC+)
    CartPsg(u8),
    /// Joyrex (SN76489)
    Sn,
    /// Y8960 의 SSG 2개
    Y8Ssg,
    /// MSX-MUSIC / FM-PAC
    Opll,
    /// Y8960 OPLL-EX
    Y8Opll,
    /// MSX-AUDIO (자리)
    Ma(u8),
    /// Y8960 OPL2
    Y8Opl,
    /// SFG 카트리지의 OPM
    Sfg(u8),
    /// Y8960 OPM
    Y8Opm,
    /// SCC·SCC-I 카트리지
    Scc(u8),
    /// Y8960 SCC
    Y8Scc,
    /// Y8960 ADPCM·PCM
    Y8Pcm,
    /// turbo R PCM·카트리지 DAC
    Pcm,
    /// MoonSound FM 18 채널 (0 = 1~9, 1 = 10~18)
    MoonFm(u8),
    /// MoonSound 웨이브 24 채널 (0 = 1~12, 1 = 13~24)
    MoonWave(u8),
    /// Makoto (YM2608): FM 6 · SSG 3 · 리듬 · ADPCM
    Makoto,
    /// FM Towns 의 YM2612: FM 6 · DAC · 리듬 · ADPCM
    TownsFm,
    /// FM Towns 의 RF5C68 8 채널
    TownsPcm,
    /// 안의 소프트웨어 MIDI 음원의 채널 (0 = 1~8, 1 = 9~16)
    Midi(u8),
}

/// 한 번에 있을 수 있는 칩(탭) 수의 넉넉한 한도
pub const MAX_CHIPS: usize = 48;
/// 한 탭의 줄 수 한도 (웨이브 12)
pub const MAX_ROWS: usize = 12;

/// 줄 이름
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineName {
    Psg(u8),
    Ssg(u8),
    Tone(u8),
    Noise,
    Scc(u8),
    Fm(u8),
    Rhythm,
    Adpcm,
    Pcm,
    Dac,
    /// MoonSound 웨이브 채널
    Wave(u8),
    /// RF5C68 PCM 채널
    PcmCh(u8),
    Midi(u8),
}

/// 창이 그리는 줄 하나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineInfo {
    pub name: LineName,
    pub voice: Voice,
    pub note: Note,
    pub vol: u8,
    /// 지금 들리는가 (끄기·혼자 듣기 반영)
    pub on: bool,
    /// 조절할 수 있는가 (Nuked OPLL 은 채널을 따로 못 만짐)
    pub adjustable: bool,
}

/// 줄 하나를 바꾸는 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineOp {
    Vol(u8),
    /// 켜기 ↔ 끄기
    Toggle,
    /// 이 줄만 듣기 ↔ 풀기
    Solo,
    /// 이 칩의 줄 모두 켜기
    AllOn,
}

const RHYTHM: u32 = 0b11_1110_0000_0000;

/// 설정 파일에 쓰는 칩 이름 ([`CfgEntry::kind`] 차례 — 바꾸면 저장한 설정이 어긋남)
pub const KINDS: [&str; 21] = [
    "psg", "dualpsg", "cartpsg", "sn76489", "y8ssg", "opll", "y8opll", "msxaudio", "y8opl", "sfg", "y8opm", "scc", "y8scc", "y8pcm", "pcm", "moonfm", "moonwave", "makoto", "townsfm", "townspcm", "midi",
];
/// 칩 하나에 남기는 줄 수 (MoonSound 웨이브 24)
pub const CFG_ROWS: usize = 24;
/// 남기는 칩 수 한도 (넘으면 새 것은 저장 안 함)
pub const CFG_MAX: usize = 32;

/// 칩 하나의 남기는 값
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CfgEntry {
    /// [`KINDS`] 번호
    pub kind: u8,
    /// 같은 종류 가운데 몇째 (카트리지 SCC 둘 등)
    pub ord: u8,
    /// 끈 줄 (비트 = 줄)
    pub off: u32,
    pub vol: [u8; CFG_ROWS],
}

const EMPTY: CfgEntry = CfgEntry { kind: 0, ord: 0, off: 0, vol: [100; CFG_ROWS] };

/// 남기는 줄 설정 — 모두 처음 값인 칩은 들어 있지 않다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LineCfg {
    e: [CfgEntry; CFG_MAX],
    n: u8,
}

impl Default for LineCfg {
    fn default() -> Self {
        Self::new()
    }
}

impl LineCfg {
    pub const fn new() -> Self {
        Self { e: [EMPTY; CFG_MAX], n: 0 }
    }

    pub fn entries(&self) -> &[CfgEntry] {
        &self.e[..usize::from(self.n)]
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    pub fn get(&self, kind: u8, ord: u8) -> Option<&CfgEntry> {
        self.entries().iter().find(|e| e.kind == kind && e.ord == ord)
    }

    /// 줄 하나의 값. 그 칩이 모두 처음 값이 되면 칸을 지운다
    pub fn set_row(&mut self, kind: u8, ord: u8, row: usize, vol: u8, off: bool) {
        if usize::from(kind) >= KINDS.len() || row >= CFG_ROWS {
            return;
        }
        let n = usize::from(self.n);
        let at = match self.entries().iter().position(|e| e.kind == kind && e.ord == ord) {
            Some(i) => i,
            None => {
                if (vol >= 100 && !off) || n >= CFG_MAX {
                    return;
                }
                self.e[n] = CfgEntry { kind, ord, ..EMPTY };
                self.n += 1;
                n
            }
        };
        let e = &mut self.e[at];
        e.vol[row] = vol.min(100);
        e.off = if off { e.off | 1 << row } else { e.off & !(1 << row) };
        if e.off == 0 && e.vol == [100; CFG_ROWS] {
            let n = usize::from(self.n);
            self.e[at..n].rotate_left(1);
            self.e[n - 1] = EMPTY;
            self.n -= 1;
        }
    }
}

/// 음원 하나(기계 자리)의 MIDI 바이트 읽기 상태
#[derive(Clone, Copy, Debug, Default)]
struct Stream {
    status: u8,
    idx: u8,
    first: u8,
    sysex: bool,
    head: [u8; 7],
    hn: u8,
}

/// GM·GS·MT-32 의 "모두 처음 값" 시스템 익스클루시브인가 (`F0` 다음 글자들)
fn is_reset(h: &[u8; 7], n: u8) -> bool {
    (n >= 4 && h[0] == 0x7E && h[2] == 0x09 && matches!(h[3], 1 | 3))
        || (n >= 7 && h[0] == 0x41 && h[2] == 0x42 && h[3] == 0x12 && h[4] == 0x40 && h[5] == 0 && h[6] == 0x7F)
        || (n >= 5 && h[0] == 0x41 && h[2] == 0x16 && h[3] == 0x12 && h[4] == 0x7F)
}

/// 소프트웨어 MIDI 음원의 채널 줄. 받는 채널(MIDI 믹서, 음원마다)과는 따로인 한 겹:
/// 끄기·혼자 듣기는 Note On 세기를 0(= 끔 신호)으로, 음량은 곡이 보낸 CC7 에 곱한다. 모두 켜짐·100 이면 바이트를 그대로 둔다
#[derive(Clone, Debug)]
pub(crate) struct LineMidi {
    lines: Lines<16>,
    dev: [Stream; MIDI_N],
    /// 곡이 마지막으로 보낸 CC7 (곱하기 전)
    cc7: [u8; 16],
    prog: [u8; 16],
    held: [u128; 16],
    /// 지금까지 음원에 넣은 음량·들림 (바뀐 것만 다시 보내려고)
    sent_vol: [u8; 16],
    sent_heard: u16,
    /// 음원마다 아직 못 보낸 채널 (메시지 사이에서만 끼워 넣음)
    pend_vol: [u16; MIDI_N],
    pend_off: [u16; MIDI_N],
    /// 음원에 무엇이든 넣은 적이 있음
    used: bool,
}

impl LineMidi {
    pub(crate) const fn new() -> Self {
        Self {
            lines: Lines::new(),
            dev: [Stream { status: 0, idx: 0, first: 0, sysex: false, head: [0; 7], hn: 0 }; MIDI_N],
            cc7: [100; 16],
            prog: [0; 16],
            held: [0; 16],
            sent_vol: [100; 16],
            sent_heard: 0xFFFF,
            pend_vol: [0; MIDI_N],
            pend_off: [0; MIDI_N],
            used: false,
        }
    }

    /// 음원 `d` 에 갈 바이트 하나를 보고, 넣을 값을 돌려준다
    #[inline]
    pub(crate) fn filter(&mut self, d: usize, b: u8) -> u8 {
        if b >= 0xF8 || d >= MIDI_N {
            return b;
        }
        self.used = true;
        if b & 0x80 != 0 {
            let reset = b == 0xF7 && self.dev[d].sysex && is_reset(&self.dev[d].head, self.dev[d].hn);
            let s = &mut self.dev[d];
            (s.sysex, s.idx, s.hn) = (b == 0xF0, 0, 0);
            s.status = if b < 0xF0 { b } else { 0 };
            if reset {
                self.cc7 = [100; 16];
                for c in 0..16 {
                    if self.lines.vol(c) != 100 {
                        self.pend_vol[d] |= 1 << c;
                    }
                }
            }
            return b;
        }
        let s = &mut self.dev[d];
        if s.sysex {
            if usize::from(s.hn) < s.head.len() {
                s.head[usize::from(s.hn)] = b;
                s.hn += 1;
            }
            return b;
        }
        if s.status == 0 {
            return b;
        }
        let (c, hi, idx, first) = (usize::from(s.status & 15), s.status & 0xF0, s.idx, s.first);
        if idx == 0 {
            s.first = b;
        }
        s.idx = if matches!(hi, 0xC0 | 0xD0) { 0 } else { idx ^ 1 };
        match (hi, idx) {
            (0xC0, _) => self.prog[c] = b,
            (0x80 | 0x90, 1) => {
                if self.lines.watching() {
                    let bit = 1u128 << (first & 127);
                    if hi == 0x90 && b != 0 {
                        self.held[c] |= bit;
                    } else {
                        self.held[c] &= !bit;
                    }
                }
                if hi == 0x90 && !self.lines.heard(c) {
                    return 0;
                }
            }
            (0xB0, 1) if first == 7 => {
                self.cc7[c] = b;
                // 끄기는 Note On 이 맡고 CC7 에는 음량만 곱함: 끈 동안 곡이 보낸 CC7 이 0 이 되면 다시 켠 뒤에도 조용함
                return (u32::from(b) * u32::from(self.lines.vol(c)) / 100) as u8;
            }
            (0xB0, 1) if matches!(first, 120 | 123) => self.held[c] = 0,
            _ => {}
        }
        b
    }

    /// 줄 설정이 바뀐 뒤: 음원에 다시 알릴 것을 적어 둠
    fn refresh(&mut self) {
        let (mut vol, mut off) = (0u16, 0u16);
        for c in 0..16 {
            let (v, h) = (self.lines.vol(c), self.lines.heard(c));
            if v != self.sent_vol[c] {
                vol |= 1 << c;
                self.sent_vol[c] = v;
            }
            if h != (self.sent_heard >> c & 1 != 0) {
                self.sent_heard ^= 1 << c;
                if !h {
                    off |= 1 << c;
                }
            }
        }
        for d in 0..MIDI_N {
            self.pend_vol[d] |= vol;
            self.pend_off[d] |= off;
        }
    }

    /// 음원이 새로 켜졌거나 기계가 리셋된 뒤: 처음 값이 아닌 음량을 다시 보냄
    pub(crate) fn resend(&mut self) {
        let mut vol = 0u16;
        for c in 0..16 {
            if self.lines.vol(c) != 100 {
                vol |= 1 << c;
            }
        }
        for p in &mut self.pend_vol {
            *p |= vol;
        }
    }

    fn pending(&self) -> bool {
        self.pend_vol.iter().chain(&self.pend_off).any(|&v| v != 0)
    }
}

impl<O: IoObserver> Msx<'_, O> {
    /// 지금 소리가 날 수 있는 칩들 (탭 차례). 소리 설정에서 끈 것(장치 스위치·믹서 음소거)은 빠짐
    pub fn line_chips(&self, out: &mut [LineChip; MAX_CHIPS]) -> usize {
        let mut all = [LineChip::Psg; MAX_CHIPS];
        let n = self.line_chips_all(&mut all);
        let mut k = 0;
        for &c in &all[..n] {
            if self.line_audible(c) {
                out[k] = c;
                k += 1;
            }
        }
        k
    }

    /// 기계에 있는 칩 전부 (꺼 둔 것도 — 저장한 값을 넣을 때·같은 종류의 차례를 셀 때)
    fn line_chips_all(&self, out: &mut [LineChip; MAX_CHIPS]) -> usize {
        let mut n = 0;
        let mut push = |c: LineChip| {
            if n < MAX_CHIPS {
                out[n] = c;
                n += 1;
            }
        };
        let carts = |f: &dyn Fn(Mapper) -> bool, g: &mut dyn FnMut(u8)| {
            for (i, c) in self.slots.carts.iter().enumerate() {
                if c.as_ref().is_some_and(|c| f(c.mapper)) {
                    g(i as u8);
                }
            }
        };
        push(LineChip::Psg);
        if self.ext.dual.on {
            push(LineChip::DualPsg);
        }
        carts(&|m| m.has_psg(), &mut |i| push(LineChip::CartPsg(i)));
        if self.ext.joyrex.on {
            push(LineChip::Sn);
        }
        let y8 = self.y8960_on();
        if y8 {
            push(LineChip::Y8Ssg);
        }
        if (self.ext.music.opll_dev || self.ext.music.force == 2 || self.cart_of(Mapper::FmPac).is_some()) && !(self.y8960_builtin() && self.cart_of(Mapper::FmPac).is_none()) {
            push(LineChip::Opll);
        }
        if y8 {
            push(LineChip::Y8Opll);
        }
        for (i, a) in self.ext.msx_audio.iter().enumerate() {
            if a.installed() {
                push(LineChip::Ma(i as u8));
            }
        }
        if y8 {
            push(LineChip::Y8Opl);
        }
        if self.ms_installed() {
            for p in 0..2 {
                push(LineChip::MoonFm(p));
            }
            for p in 0..2 {
                push(LineChip::MoonWave(p));
            }
        }
        if self.ext.makoto.present() {
            push(LineChip::Makoto);
        }
        carts(&|m| m == Mapper::Sfg, &mut |i| push(LineChip::Sfg(i)));
        if y8 {
            push(LineChip::Y8Opm);
        }
        if self.ext.fmd.is_some() {
            push(LineChip::TownsFm);
            push(LineChip::TownsPcm);
        }
        carts(&|m| m.has_scc(), &mut |i| push(LineChip::Scc(i)));
        if y8 {
            push(LineChip::Y8Scc);
            push(LineChip::Y8Pcm);
        }
        if self.ch_present(Ch::Pcm) {
            push(LineChip::Pcm);
        }
        if self.ext.synth.midibus.is_some() {
            push(LineChip::Midi(0));
            push(LineChip::Midi(1));
        }
        n
    }

    /// 그 칩이 지금 소리를 낼 수 있는가
    fn line_audible(&self, c: LineChip) -> bool {
        use LineChip as C;
        let g = &self.sound.gate;
        let on = |ch: Ch| !g.muted(ch);
        match c {
            C::Psg => on(Ch::Psg),
            C::DualPsg => self.dual_on() && on(Ch::Dual),
            C::CartPsg(i) => !g.psg2_off && on(if self.cart(i).is_some_and(|c| c.mapper == Mapper::MfrSccP) { Ch::Mfr } else { Ch::Yamanooto }),
            C::Sn => self.joyrex_on() && on(Ch::Joyrex),
            C::Y8Ssg | C::Y8Opll | C::Y8Opl | C::Y8Opm | C::Y8Scc | C::Y8Pcm => on(Ch::Y8960),
            C::Opll => self.main_opll_on() && on(Ch::Mm),
            C::Ma(a) => self.ext.msx_audio.get(usize::from(a)).is_some_and(|x| x.on()) && on(if a == 0 { Ch::Ma } else { Ch::Ma2 }),
            C::Sfg(_) => on(Ch::Sfg),
            C::Scc(i) => match self.cart(i).map(|c| c.mapper) {
                Some(Mapper::Yamanooto) => on(Ch::Scc) && on(Ch::Yamanooto),
                Some(Mapper::MfrSccP) => on(Ch::Scc) && on(Ch::Mfr),
                _ => on(Ch::Scc),
            },
            C::Pcm => on(Ch::Pcm),
            C::MoonFm(_) | C::MoonWave(_) => self.ms_on() && on(Ch::Ms),
            C::Makoto => self.makoto_on() && on(Ch::Mk),
            C::TownsFm | C::TownsPcm => on(Ch::Fmt),
            C::Midi(_) => {
                // MIDI 단자가 있거나 (전면창 파일 연주로) 이미 소리를 넣은 적이 있고, 소리 낼 음원이 있을 때
                let sy = &self.ext.synth;
                on(Ch::Midi)
                    && (midi_jacks(self) != 0 || sy.lines.used)
                    && sy.midibus.as_deref().is_some_and(|b| b.devs().iter().zip(sy.midi_dev_eng).any(|(d, e)| d.active && e != MidiEngine::None))
            }
        }
    }

    /// 줄 수와 리듬 줄이 있는가 (탭의 "9+리듬")
    pub fn line_rows(&self, c: LineChip) -> usize {
        use LineChip as C;
        match c {
            C::Psg | C::DualPsg | C::CartPsg(_) => 3,
            C::Sn => 4,
            C::Y8Ssg => 6,
            C::Opll | C::Y8Opll | C::Y8Opl => 10,
            C::Ma(_) => 11,
            C::Sfg(_) | C::Y8Opm => 8,
            C::Scc(_) | C::Y8Scc => 5,
            C::Y8Pcm => 2,
            C::Pcm => 1,
            C::MoonFm(_) => 9,
            C::MoonWave(_) => 12,
            C::Makoto => 11,
            C::TownsFm => 9,
            C::TownsPcm | C::Midi(_) => 8,
        }
    }

    fn cart(&self, i: u8) -> Option<&Cart> {
        self.slots.carts.get(usize::from(i)).and_then(Option::as_ref)
    }

    /// 줄 `r` 의 설정이 사는 곳과 그 안의 줄 비트들
    fn line_store(&mut self, c: LineChip, r: usize) -> Option<(&mut dyn LineStore, u32)> {
        use LineChip as C;
        if r >= self.line_rows(c) {
            return None;
        }
        let one = 1u32 << r.min(23);
        let fm = if r == 9 { RHYTHM } else { one };
        Some(match c {
            C::Psg => (&mut self.sound.psg.lines, one),
            C::DualPsg => (&mut self.ext.dual.psg.lines, one),
            C::CartPsg(i) => (&mut self.slots.carts.get_mut(usize::from(i))?.as_mut()?.psg.lines, one),
            C::Sn => (&mut self.ext.joyrex.sn.lines, one),
            C::Y8Ssg => (&mut self.ext.y8960.as_mut()?.core.ssg[r / 3].lines, 1 << (r % 3)),
            C::Opll => (&mut self.ext.music.opll.lines, fm),
            C::Y8Opll => (&mut self.ext.y8960.as_mut()?.core.opll.lines, fm),
            C::Ma(a) => (&mut self.ext.msx_audio.get_mut(usize::from(a))?.opl.as_deref_mut()?.lines, if r == 10 { 1 << 14 } else { fm }),
            C::Y8Opl => (&mut self.ext.y8960.as_mut()?.opl.lines, fm),
            C::Sfg(i) => (&mut self.slots.carts.get_mut(usize::from(i))?.as_mut()?.sfg.opm.lines, one),
            C::Y8Opm => (&mut self.ext.y8960.as_mut()?.core.opm.lines, one),
            C::Scc(i) => (&mut self.slots.carts.get_mut(usize::from(i))?.as_mut()?.scc.lines, one),
            C::Y8Scc => (&mut self.ext.y8960.as_mut()?.core.scc.lines, one),
            C::Y8Pcm => {
                let y = self.ext.y8960.as_mut()?;
                if r == 0 { (&mut y.core.adpcm_lines, 1) } else { (&mut y.core.pcm_lines, 1) }
            }
            C::Pcm => (&mut self.sound.pcm_lines, 1),
            C::MoonFm(p) => (&mut self.ext.moon.opl4.fm_lines, one << (u32::from(p) * 9)),
            C::MoonWave(p) => (&mut self.ext.moon.opl4.wave_lines, one << (u32::from(p) * 12)),
            C::Makoto => (&mut self.ext.makoto.chip.lines, one),
            C::TownsFm => {
                let d = &mut self.ext.fmd.as_deref_mut()?.c;
                match r {
                    6 => (&mut d.dac_lines, 1),
                    7 => (&mut d.ym.lines, 1 << 9),
                    8 => (&mut d.ym.lines, 1 << 10),
                    _ => (&mut d.ym.lines, one),
                }
            }
            C::TownsPcm => (&mut self.ext.fmd.as_deref_mut()?.c.rf_lines, one),
            C::Midi(p) => (&mut self.ext.synth.lines.lines, one << (u32::from(p) * 8)),
        })
    }

    /// 줄 `r` 의 이름·악기·음·음량
    pub fn line_info(&mut self, c: LineChip, r: usize) -> Option<LineInfo> {
        use LineChip as C;
        let (s, mask) = self.line_store(c, r)?;
        let first = mask.trailing_zeros() as usize;
        let (vol, on) = (s.vol(first), s.heard(first));
        let k = r as u8;
        let opll = |o: &msx_audio::opll::Opll| if r == 9 { (LineName::Rhythm, (Voice::Rhythm, o.line_rhythm())) } else { (LineName::Fm(k), o.line_voice(r)) };
        let opl = |o: &msx_audio::opl::Opl| match r {
            9 => (LineName::Rhythm, (Voice::Rhythm, o.line_rhythm())),
            10 => (LineName::Adpcm, (Voice::Adpcm, if o.adpcm_playing() { Note::Play } else { Note::Off })),
            _ => (LineName::Fm(k), o.line_voice(r)),
        };
        let (name, (voice, note)) = match c {
            C::Psg => (LineName::Psg(k), self.sound.psg.line_voice(r)),
            C::DualPsg => (LineName::Psg(k), self.ext.dual.psg.line_voice(r)),
            C::CartPsg(i) => (LineName::Psg(k), self.cart(i)?.psg.line_voice(r)),
            C::Sn => (if r == 3 { LineName::Noise } else { LineName::Tone(k) }, self.ext.joyrex.sn.line_voice(r)),
            C::Y8Ssg => (LineName::Ssg(k), self.ext.y8960.as_ref()?.core.ssg[r / 3].line_voice(r % 3)),
            C::Opll => opll(&self.ext.music.opll),
            C::Y8Opll => opll(&self.ext.y8960.as_ref()?.core.opll),
            C::Ma(a) => opl(self.ext.msx_audio.get(usize::from(a))?.opl.as_deref()?),
            C::Y8Opl => opl(self.ext.y8960.as_ref()?.opl),
            C::Sfg(i) => (LineName::Fm(k), self.cart(i)?.sfg.opm.line_voice(r)),
            C::Y8Opm => (LineName::Fm(k), self.ext.y8960.as_ref()?.core.opm.line_voice(r)),
            C::Scc(i) => (LineName::Scc(k), self.cart(i)?.scc.line_voice(r)),
            C::Y8Scc => (LineName::Scc(k), self.ext.y8960.as_ref()?.core.scc.line_voice(r)),
            C::Y8Pcm if r == 0 => (LineName::Adpcm, (Voice::Adpcm, if self.ext.y8960.as_ref()?.opl.adpcm_playing() { Note::Play } else { Note::Off })),
            C::Y8Pcm | C::Pcm => (LineName::Pcm, (Voice::Pcm, Note::Off)),
            C::MoonFm(p) => {
                let ch = usize::from(p) * 9 + r;
                (LineName::Fm(ch as u8), self.ext.moon.opl4.line_fm_voice(ch))
            }
            C::MoonWave(p) => {
                let ch = usize::from(p) * 12 + r;
                (LineName::Wave(ch as u8), self.ext.moon.opl4.line_wave_voice(ch))
            }
            C::Makoto => {
                let y = &self.ext.makoto.chip;
                let clock = crate::spcart::MK_CLOCK as u32;
                match r {
                    0..=5 => (LineName::Fm(k), y.line_fm_voice(r, clock)),
                    6..=8 => (LineName::Ssg(k - 6), y.line_ssg_voice(r - 6, clock)),
                    9 => (LineName::Rhythm, (Voice::Rhythm, y.line_rhythm())),
                    _ => (LineName::Adpcm, (Voice::Adpcm, if y.line_adpcm_playing() { Note::Play } else { Note::Off })),
                }
            }
            C::TownsFm => {
                let d = &self.ext.fmd.as_deref()?.c;
                match r {
                    5 if d.dac_en != 0 => (LineName::Fm(k), (d.ym.line_fm_voice(r, crate::fmtchip::YM_CLOCK).0, Note::Off)),
                    0..=5 => (LineName::Fm(k), d.ym.line_fm_voice(r, crate::fmtchip::YM_CLOCK)),
                    6 => (LineName::Dac, (Voice::Pcm, if d.dac_en != 0 { Note::Play } else { Note::Off })),
                    7 => (LineName::Rhythm, (Voice::Rhythm, d.ym.line_rhythm())),
                    _ => (LineName::Adpcm, (Voice::Adpcm, if d.ym.line_adpcm_playing() { Note::Play } else { Note::Off })),
                }
            }
            C::TownsPcm => {
                let d = &self.ext.fmd.as_deref()?.c;
                (LineName::PcmCh(k), (Voice::Pcm, if d.rf_ena != 0 && d.rf[r].on != 0 { Note::Play } else { Note::Off }))
            }
            C::Midi(p) => {
                let ch = usize::from(p) * 8 + r;
                let received = self.midi_received(ch);
                let m = &self.ext.synth.lines;
                let voice = if !received {
                    Voice::NotHeard
                } else if ch == 9 {
                    Voice::Percussion
                } else {
                    Voice::Program(m.prog[ch])
                };
                let h = m.held[ch];
                let note = if h == 0 {
                    Note::Off
                } else if ch == 9 {
                    Note::Perc
                } else {
                    Note::Midi(127 - h.leading_zeros() as u8)
                };
                (LineName::Midi(ch as u8), (voice, note))
            }
        };
        let adjustable = voice != Voice::Pair && voice != Voice::NotHeard;
        Some(LineInfo { name, voice, note, vol, on, adjustable })
    }

    /// 소프트웨어 음원 하나라도 채널 `ch` 를 받는가 (MIDI 믹서의 받는 채널)
    fn midi_received(&self, ch: usize) -> bool {
        let sy = &self.ext.synth;
        sy.midibus.as_deref().is_some_and(|b| b.devs().iter().any(|d| d.active && d.rx_mask >> ch & 1 != 0))
    }

    /// 같은 칩을 나눠 보이는 탭들
    fn line_pages(c: LineChip) -> ([LineChip; 2], usize) {
        use LineChip as C;
        match c {
            C::MoonFm(_) => ([C::MoonFm(0), C::MoonFm(1)], 2),
            C::MoonWave(_) => ([C::MoonWave(0), C::MoonWave(1)], 2),
            C::Midi(_) => ([C::Midi(0), C::Midi(1)], 2),
            _ => ([c, c], 1),
        }
    }

    /// 줄을 바꾼다. 바꿨으면 true. 음량·끄기는 [`LineCfg`] 에도 남긴다
    pub fn line_op(&mut self, c: LineChip, r: usize, op: LineOp) -> bool {
        let rows = self.line_rows(c);
        let (pages, np) = Self::line_pages(c);
        if op == LineOp::AllOn {
            for &t in &pages[..np] {
                for i in 0..self.line_rows(t) {
                    if let Some((s, mask)) = self.line_store(t, i) {
                        s.set_off(mask, false);
                        s.set_solo(0);
                    }
                }
            }
        } else {
            if !self.line_info(c, r).is_some_and(|i| i.adjustable) {
                return false;
            }
            match op {
                LineOp::Vol(v) => {
                    let Some((s, mut mask)) = self.line_store(c, r) else { return false };
                    while mask != 0 {
                        s.set_vol(mask.trailing_zeros() as usize, v);
                        mask &= mask - 1;
                    }
                }
                LineOp::Toggle => {
                    let Some((s, mask)) = self.line_store(c, r) else { return false };
                    let heard = s.heard(mask.trailing_zeros() as usize);
                    if s.solo() != 0 {
                        // 혼자 듣기 중: 듣는 줄 묶음에 넣고 뺌
                        let m = if heard { s.solo() & !mask } else { s.solo() | mask };
                        s.set_solo(m);
                    } else {
                        s.set_off(mask, heard);
                    }
                }
                LineOp::Solo => {
                    // 이미 이 줄만 듣는 중이면 풀고, 아니면 이 칩(탭)의 다른 줄을 모두 조용히
                    let mut alone = true;
                    for i in 0..rows {
                        if let Some((s, mask)) = self.line_store(c, i) {
                            let heard = s.solo() != 0 && s.heard(mask.trailing_zeros() as usize);
                            alone &= heard == (i == r);
                        }
                    }
                    for i in 0..rows {
                        if let Some((s, _)) = self.line_store(c, i) {
                            s.set_solo(if alone { 0 } else { NOBODY });
                        }
                    }
                    if !alone && let Some((s, mask)) = self.line_store(c, r) {
                        let m = s.solo() | mask;
                        s.set_solo(m);
                    }
                }
                LineOp::AllOn => {}
            }
        }
        self.line_remember(c);
        if matches!(c, LineChip::Midi(_)) {
            self.ext.synth.lines.refresh();
            self.line_midi_flush();
        }
        true
    }

    /// 설정 파일의 (종류, 같은 종류 가운데 몇째, 첫 줄)
    fn cfg_key(all: &[LineChip], c: LineChip) -> (u8, u8, usize) {
        use LineChip as C;
        let (kind, base) = match c {
            C::Psg => (0, 0),
            C::DualPsg => (1, 0),
            C::CartPsg(_) => (2, 0),
            C::Sn => (3, 0),
            C::Y8Ssg => (4, 0),
            C::Opll => (5, 0),
            C::Y8Opll => (6, 0),
            C::Ma(_) => (7, 0),
            C::Y8Opl => (8, 0),
            C::Sfg(_) => (9, 0),
            C::Y8Opm => (10, 0),
            C::Scc(_) => (11, 0),
            C::Y8Scc => (12, 0),
            C::Y8Pcm => (13, 0),
            C::Pcm => (14, 0),
            C::MoonFm(p) => (15, usize::from(p) * 9),
            C::MoonWave(p) => (16, usize::from(p) * 12),
            C::Makoto => (17, 0),
            C::TownsFm => (18, 0),
            C::TownsPcm => (19, 0),
            C::Midi(p) => (20, usize::from(p) * 8),
        };
        let ord = match c {
            C::Ma(a) => usize::from(a),
            C::CartPsg(_) | C::Sfg(_) | C::Scc(_) => all.iter().take_while(|&&a| a != c).filter(|&&a| core::mem::discriminant(&a) == core::mem::discriminant(&c)).count(),
            _ => 0,
        };
        (kind, ord as u8, base)
    }

    /// 칩 `c` 의 지금 음량·끄기를 남길 값에 적음
    fn line_remember(&mut self, c: LineChip) {
        let mut all = [LineChip::Psg; MAX_CHIPS];
        let n = self.line_chips_all(&mut all);
        let (pages, np) = Self::line_pages(c);
        for &t in &pages[..np] {
            let (kind, ord, base) = Self::cfg_key(&all[..n], t);
            for r in 0..self.line_rows(t) {
                let Some((s, mask)) = self.line_store(t, r) else { continue };
                let first = mask.trailing_zeros() as usize;
                let (vol, off) = (s.vol(first), s.muted(first));
                self.sound.line_cfg.set_row(kind, ord, base + r, vol, off);
            }
        }
    }

    /// 남긴 값을 칩들에 넣음 (혼자 듣기는 그대로)
    pub fn lines_apply(&mut self) {
        let mut all = [LineChip::Psg; MAX_CHIPS];
        let n = self.line_chips_all(&mut all);
        for &c in &all[..n] {
            let (kind, ord, base) = Self::cfg_key(&all[..n], c);
            let e = self.sound.line_cfg.get(kind, ord).copied();
            for r in 0..self.line_rows(c) {
                let (vol, off) = e.map_or((100, false), |e| (e.vol[base + r], e.off >> (base + r) & 1 != 0));
                let Some((s, mut mask)) = self.line_store(c, r) else { continue };
                let first = mask.trailing_zeros() as usize;
                if s.muted(first) != off {
                    s.set_off(mask, off);
                }
                if s.vol(first) != vol {
                    while mask != 0 {
                        s.set_vol(mask.trailing_zeros() as usize, vol);
                        mask &= mask - 1;
                    }
                }
            }
        }
        self.ext.synth.lines.refresh();
    }

    pub fn line_cfg(&self) -> &LineCfg {
        &self.sound.line_cfg
    }

    /// 설정 파일에서 읽은 값을 넣음 (같으면 아무것도 안 함)
    pub fn set_line_cfg(&mut self, cfg: &LineCfg) {
        if self.sound.line_cfg != *cfg {
            self.sound.line_cfg = *cfg;
            self.lines_apply();
            self.line_midi_flush();
        }
    }

    /// 프레임마다: 남긴 값이 있으면 다시 넣음 (카트리지를 새로 꽂았거나 칩이 새로 만들어진 때)
    pub(crate) fn lines_frame(&mut self) {
        if !self.sound.line_cfg.is_empty() {
            self.lines_apply();
        }
        self.line_midi_flush();
    }

    /// 소프트웨어 음원에 못 보낸 끄기·음량을 메시지 사이에 끼워 보냄
    pub(crate) fn line_midi_flush(&mut self) {
        if !self.ext.synth.lines.pending() {
            return;
        }
        for d in 0..MIDI_N {
            let dev = self.ext.synth.midibus.as_deref().filter(|b| d < b.n).map(|b| (b.dev[d].active, b.dev[d].rx_mask));
            let m = &mut self.ext.synth.lines;
            let (Some((active, rx)), eng) = (dev, self.ext.synth.midi_dev_eng[d]) else {
                (m.pend_vol[d], m.pend_off[d]) = (0, 0);
                continue;
            };
            let s = &m.dev[d];
            if active && eng != MidiEngine::None && (s.sysex || s.idx != 0) {
                continue; // 메시지 가운데 — 다음에
            }
            let (vol, off) = (core::mem::take(&mut m.pend_vol[d]), core::mem::take(&mut m.pend_off[d]));
            if !active || eng == MidiEngine::None {
                continue;
            }
            let cc7 = m.cc7;
            let mut buf = [(0u8, 0u32); 16 * 12];
            let mut k = 0;
            let mut put = |bytes: &[u8]| {
                for &b in bytes {
                    buf[k] = (b, 0);
                    k += 1;
                }
            };
            for c in 0..16u8 {
                if rx >> c & 1 == 0 {
                    continue;
                }
                let st = 0xB0 | c;
                if off >> c & 1 != 0 {
                    put(&[st, 64, 0, 123, 0, 120, 0]); // 러닝 스테이터스
                }
                if vol >> c & 1 != 0 {
                    put(&[st, 7, cc7[usize::from(c)]]);
                }
            }
            if k > 0 {
                self.midi_dev_feed(d, &buf[..k]);
            }
        }
    }

    /// 파형·최대값을 모을 칩 (`None` = 창이 닫힘, 아무것도 모으지 않음)
    pub fn line_watch(&mut self, c: Option<LineChip>) {
        if self.sound.line_watched != c {
            self.sound.line_watched = c;
            self.for_all_lines(&mut |s| s.set_watch(false));
            self.ext.synth.lines.held = [0; 16];
        }
        let Some(c) = c else { return };
        for r in 0..self.line_rows(c) {
            if let Some((s, _)) = self.line_store(c, r) {
                s.set_watch(true);
            }
        }
    }

    /// 줄 `r` 의 최근 파형을 `wave` 에 담고, 마지막으로 읽은 뒤의 최대 크기([`FULL`] 눈금)를 돌려줌
    pub fn line_read(&mut self, c: LineChip, r: usize, wave: &mut [i16; WAVE]) -> u16 {
        wave.fill(0);
        let Some((s, mut mask)) = self.line_store(c, r) else { return 0 };
        let mut peak = 0;
        let mut one = [0i16; WAVE];
        while mask != 0 {
            let i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let p = s.take_peak(i);
            if p == 0 {
                continue;
            }
            peak = peak.max(p);
            s.wave(i, &mut one);
            for (o, &v) in wave.iter_mut().zip(&one) {
                *o = o.saturating_add(v);
            }
        }
        peak
    }

    /// 있는 줄 저장소 모두에 `f`
    fn for_all_lines(&mut self, f: &mut dyn FnMut(&mut dyn LineStore)) {
        f(&mut self.sound.psg.lines);
        f(&mut self.sound.pcm_lines);
        f(&mut self.ext.dual.psg.lines);
        f(&mut self.ext.joyrex.sn.lines);
        f(&mut self.ext.music.opll.lines);
        for c in self.slots.carts.iter_mut().flatten() {
            f(&mut c.psg.lines);
            f(&mut c.scc.lines);
            f(&mut c.sfg.opm.lines);
        }
        for a in &mut self.ext.msx_audio {
            if let Some(o) = a.opl.as_deref_mut() {
                f(&mut o.lines);
            }
        }
        if let Some(y) = self.ext.y8960.as_mut() {
            f(&mut y.opl.lines);
            f(&mut y.core.opll.lines);
            f(&mut y.core.opm.lines);
            f(&mut y.core.scc.lines);
            f(&mut y.core.pcm_lines);
            f(&mut y.core.adpcm_lines);
            for p in &mut y.core.ssg {
                f(&mut p.lines);
            }
        }
        f(&mut self.ext.moon.opl4.fm_lines);
        f(&mut self.ext.moon.opl4.wave_lines);
        f(&mut self.ext.makoto.chip.lines);
        if let Some(d) = self.ext.fmd.as_deref_mut() {
            f(&mut d.c.ym.lines);
            f(&mut d.c.dac_lines);
            f(&mut d.c.rf_lines);
        }
        f(&mut self.ext.synth.lines.lines);
    }

    /// 기계 리셋·상태 불러오기: 혼자 듣기를 풀고 남긴 음량·끄기를 다시 넣음
    pub(crate) fn lines_reset(&mut self) {
        self.sound.line_watched = None;
        self.for_all_lines(&mut |s| s.clear());
        let m = &mut self.ext.synth.lines;
        m.sent_vol = [100; 16];
        m.sent_heard = 0xFFFF;
        m.held = [0; 16];
        self.lines_apply();
        self.ext.synth.lines.resend();
    }
}


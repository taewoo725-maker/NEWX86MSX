// made in Kim.T.W. 수정일 : 2026-12-12
//! 설정 창 소리 탭의 음원 스위치 (9.0.23 `fe_extdev.inc` 의 `snd_sws`·`snd_sw_set_value`·`snd_fmt_set`·`snd_sw_apply` 와 `fe.c` 의 딥스위치 칸).
//!
//! 칸 값: MSX 포트 장치(MSX-MUSIC·MSX-AUDIO·MoonSound·Dual PSG·Joyrex·Makoto·FM Towns)는 0 따름(AUTO) · 1 끔 · 2 켬 (설정에 저장),
//! 나머지(카트리지·내장 음원·MIDI)는 믹서 음소거, 스테레오는 믹서의 스테레오. 메모리·롬이 필요한 일은 [`Host`] 가 한다 (장치 접근이 없어 호스트에서 시험).

use crate::settings::{Mixer, Settings};
use msx_core::engine::MusicEngine;
use msx_core::machine::Machine;
use msx_core::msx::{self, Ch, IoObserver, Msx, SndDev};

/// 칸 번호 ([`View`] 의 차례)
pub const MUSIC: usize = 0;
pub const AUDIO: usize = 1;
/// X86 사운드팩 전체 (MSX-MUSIC 은 빼고 다섯)
pub const PACK: usize = 2;
pub const MOON: usize = 3;
pub const DUAL: usize = 4;
pub const JOY: usize = 5;
pub const MAKOTO: usize = 6;
pub const PSG2: usize = 7;
pub const SCC: usize = 8;
pub const SFG: usize = 9;
pub const MMX: usize = 10;
pub const PCM: usize = 11;
pub const FMT: usize = 12;
pub const MIDI: usize = 13;
pub const STEREO: usize = 14;
pub const N: usize = 15;

/// FM 음원 엔진 이름 (설정 `OpllEngine`·`AudioEngine` 의 번호, 0 = 기본)
pub const OPLL_ENGINES: [&str; 2] = ["emu2413", "Nuked OPLL"];
pub const AUDIO_ENGINES: [&str; 1] = ["emu8950"];

/// 칸 하나의 지금 모습
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CellView {
    /// 0 따름(AUTO)·섞임 · 1 끔 · 2 켬
    pub st: u8,
    /// 지금 실제로 켜져 있는가
    pub on: bool,
    /// 이 기종에서 쓸 수 있는가 (아니면 흐림)
    pub present: bool,
}

pub type View = [CellView; N];

/// AUTO(따름)가 있는 칸인가
pub const fn can_follow(cell: usize) -> bool {
    matches!(cell, MUSIC | AUDIO | MOON | DUAL | JOY | MAKOTO | FMT)
}

/// 장치 칸 → 장치
pub const fn dev_of(cell: usize) -> Option<SndDev> {
    Some(match cell {
        MUSIC => SndDev::MsxMusic,
        AUDIO => SndDev::MsxAudio,
        MOON => SndDev::Moon,
        DUAL => SndDev::DualPsg,
        JOY => SndDev::Joyrex,
        MAKOTO => SndDev::Makoto,
        _ => return None,
    })
}

/// 설정의 스위치 자리 (`Settings::snd_sw` — [`SndDev::ALL`] 차례)
const fn at(d: SndDev) -> usize {
    match d {
        SndDev::Moon => 0,
        SndDev::DualPsg => 1,
        SndDev::Joyrex => 2,
        SndDev::Makoto => 3,
        SndDev::MsxMusic => 4,
        SndDev::MsxAudio => 5,
    }
}

/// 믹서 음소거를 쓰는 칸의 채널
const fn mix_ch(cell: usize) -> Option<Ch> {
    Some(match cell {
        SCC => Ch::Scc,
        SFG => Ch::Sfg,
        MMX => Ch::Mmx,
        PCM => Ch::Pcm,
        MIDI => Ch::Midi,
        _ => return None,
    })
}

/// 메모리가 필요한 일 (껍데기)
pub trait Host<'a, O: IoObserver> {
    /// 장치를 켜기 전에 필요한 메모리·롬을 끼운다. 못 하면 `false`
    fn prepare(&mut self, m: &mut Machine<'a, Msx<'a, O>>, d: SndDev) -> bool;
    /// FM Towns 장치를 붙이거나 뗀다
    fn fm_towns(&mut self, m: &mut Machine<'a, Msx<'a, O>>, on: bool);
}

fn psg2_present<O: IoObserver>(m: &Msx<'_, O>) -> bool {
    m.ch_present(Ch::Yamanooto) || m.ch_present(Ch::Mfr)
}

/// 지금 모든 칸
pub fn view<O: IoObserver>(m: &Msx<'_, O>, mx: &Mixer, cur: &Settings) -> View {
    let mut v = [CellView::default(); N];
    for (c, out) in v.iter_mut().enumerate() {
        *out = if let Some(d) = dev_of(c) {
            let st = cur.snd_sw[at(d)].unwrap_or(0);
            let on = m.snd_dev_on(d);
            // MSX-MUSIC 은 내장·FM-PAC 이 없고 정한 것도 없으면 흐림 (9.0.23)
            CellView {
                st,
                on,
                present: c != MUSIC || on || st != 0,
            }
        } else if c == FMT {
            CellView {
                st: cur.fm_towns.unwrap_or(0),
                on: m.ch_present(Ch::Fmt),
                present: true,
            }
        } else if c == STEREO {
            CellView {
                st: if mx.stereo { 2 } else { 1 },
                on: mx.stereo,
                present: true,
            }
        } else if c == PACK {
            CellView::default()
        } else {
            let (present, muted) = match mix_ch(c) {
                None => (psg2_present(m), mx.psg2_mute),
                Some(Ch::Scc) => (
                    m.ch_present(Ch::Scc) || psg2_present(m),
                    mx.mute[Ch::Scc as usize],
                ),
                Some(ch) => (present(m, ch), mx.mute[ch as usize]),
            };
            let on = present && !muted;
            CellView {
                st: if on { 2 } else { 1 },
                on,
                present,
            }
        };
    }
    let (mut on, mut n) = (0, 0);
    for d in SndDev::ALL {
        if d != SndDev::MsxMusic {
            n += 1;
            on += u32::from(m.snd_dev_on(d));
        }
    }
    v[PACK] = CellView {
        st: if on == n {
            2
        } else if on == 0 {
            1
        } else {
            0
        },
        on: on == n,
        present: true,
    };
    v
}

/// Enter: 켜져 있으면 끄고 아니면 켠다
pub fn flip_value(v: CellView) -> u8 {
    if v.on { 1 } else { 2 }
}

fn fm_apply<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    mx: &mut Mixer,
    cur: &Settings,
    host: &mut impl Host<'a, O>,
) {
    let want = cur.fm_towns == Some(2);
    if want {
        mx.mute[Ch::Pcm as usize] = true; // 교차: FM Towns 가 켜져 있으면 PCM 은 음소거
    }
    if m.dev.ch_present(Ch::Fmt) != want {
        host.fm_towns(m, want);
    }
}

fn fm_set<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    mx: &mut Mixer,
    cur: &mut Settings,
    v: u8,
    host: &mut impl Host<'a, O>,
) {
    cur.fm_towns = Some(v);
    // 교차: FM Towns 를 켜면 Makoto 는 끔
    if v == 2 && (m.dev.snd_dev_on(SndDev::Makoto) || cur.snd_sw[at(SndDev::Makoto)] == Some(2)) {
        msx::snd_dev_set(m, SndDev::Makoto, false);
        cur.snd_sw[at(SndDev::Makoto)] = Some(1);
    }
    fm_apply(m, mx, cur, host);
}

fn dev_set<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    mx: &mut Mixer,
    cur: &mut Settings,
    d: SndDev,
    v: u8,
    host: &mut impl Host<'a, O>,
) -> Result<(), SndDev> {
    if v == 2 {
        if !m.dev.snd_dev_on(d) && !(host.prepare(m, d) && msx::snd_dev_set(m, d, true)) {
            return Err(d); // 필요한 롬·메모리가 없음: 값은 그대로
        }
        cur.snd_sw[at(d)] = Some(2);
        if d == SndDev::Makoto && (m.dev.ch_present(Ch::Fmt) || cur.fm_towns == Some(2)) {
            fm_set(m, mx, cur, 1, host); // 교차: Makoto 를 켜면 FM Towns 끔
        }
    } else {
        if v == 1 && m.dev.snd_dev_on(d) {
            msx::snd_dev_set(m, d, false);
        }
        cur.snd_sw[at(d)] = Some(v);
    }
    Ok(())
}

/// 칸에 값을 넣는다. `Err` = 필요한 롬·메모리가 없어 켜지 못한 장치. 부르는 쪽은 뒤에 믹서를 기계에 다시 넣는다
pub fn set<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    mx: &mut Mixer,
    cur: &mut Settings,
    cell: usize,
    v: u8,
    host: &mut impl Host<'a, O>,
) -> Result<(), SndDev> {
    let now = view(&m.dev, mx, cur);
    if cell >= N || !now[cell].present || v > 2 || (v == 0 && !can_follow(cell)) {
        return Ok(());
    }
    if let Some(d) = dev_of(cell) {
        return dev_set(m, mx, cur, d, v, host);
    }
    match cell {
        FMT => fm_set(m, mx, cur, v, host),
        PACK => {
            let mut failed = Ok(());
            for d in SndDev::ALL {
                // 끔은 스위치로 켠 것(값 2)만
                if d == SndDev::MsxMusic
                    || (v == 1 && !(cur.snd_sw[at(d)] == Some(2) && m.dev.snd_dev_on(d)))
                {
                    continue;
                }
                failed = failed.and(dev_set(m, mx, cur, d, v, host));
            }
            return failed;
        }
        STEREO => mx.stereo = v == 2,
        PSG2 => mx.psg2_mute = v == 1,
        _ => {
            if let Some(ch) = mix_ch(cell) {
                mx.mute[ch as usize] = v == 1;
                if ch == Ch::Pcm && v == 2 && m.dev.ch_present(Ch::Fmt) {
                    fm_set(m, mx, cur, 1, host); // 교차: PCM 을 켜면 FM Towns 끔
                }
            }
        }
    }
    Ok(())
}

/// 기종을 연 뒤·상태를 읽은 뒤: **기종에 있는 것과 꽂힌 카트리지의 음원·MIDI 만 켠다** (2026-12-04 마스터님 결정).
/// 저장해 둔 켬·끔은 되살리지 않는다 — 장치 스위치는 모두 "따름", 있는 음원의 음소거는 푼다. 창에서 바꾼 것은 이번에 켠 동안만
pub fn apply_saved<'a, O: IoObserver>(
    m: &mut Machine<'a, Msx<'a, O>>,
    mx: &mut Mixer,
    cur: &mut Settings,
    host: &mut impl Host<'a, O>,
) {
    for v in cur
        .snd_sw
        .iter_mut()
        .chain(core::iter::once(&mut cur.fm_towns))
    {
        if v.is_some() {
            *v = Some(0);
        }
    }
    fm_apply(m, mx, cur, host);
    for cell in [SCC, SFG, MMX, PCM, MIDI] {
        if let Some(ch) = mix_ch(cell) {
            mx.mute[ch as usize] = false;
        }
    }
    mx.psg2_mute = false;
    apply_engines(m, cur);
}

/// 이 기종·카트리지에 정말 있는 채널인가 (소리 탭·상태 아이콘). MIDI 합성은 MIDI 단자가 있어야 있는 것
pub fn present<O: IoObserver>(m: &Msx<'_, O>, c: Ch) -> bool {
    m.ch_present(c) && (c != Ch::Midi || msx::midi_jacks(m) != 0)
}

/// 특수 카트리지 종류가 가진 음원 장치 (`spcat` kind)
const fn cart_dev(kind: i32) -> Option<SndDev> {
    Some(match kind {
        34 => SndDev::Moon,
        14 => SndDev::Joyrex,
        75 => SndDev::DualPsg,
        76 => SndDev::Makoto,
        12 | 25 | 26 | 46 => SndDev::MsxAudio,
        _ => return None,
    })
}

/// 카트리지가 바뀌면 그 장치의 스위치는 "따름"으로 (9.0.23: 꽂기·빼기가 우선). `seen` = 지난번의 슬롯별 종류
/// `gone` = 그런 장치마다 (뒤에서 롬을 기다리던 것을 그만두게)
pub fn carts_changed<const S: usize>(
    seen: &mut [Option<i32>; S],
    now: [Option<i32>; S],
    cur: &mut Settings,
    mut gone: impl FnMut(SndDev),
) {
    for (old, new) in seen.iter_mut().zip(now) {
        if *old != new {
            for d in [*old, new].into_iter().flatten().filter_map(cart_dev) {
                gone(d);
                if cur.snd_sw[at(d)].is_some() {
                    cur.snd_sw[at(d)] = Some(0);
                }
            }
            *old = new;
        }
    }
}

/// 꺼 둔 음원에 프로그램이 소리를 내려 할 때의 알림 (9.0.23): 제목과 세부를 한 줄로
pub fn off_notice(w: &mut impl core::fmt::Write, ch: Ch) -> core::fmt::Result {
    let (a, b) = match crate::lang::get() {
        0 => (
            "프로그램이 이 음원을 쓰는데 꺼져 있습니다",
            "속성 → 사운드에서 켜 주세요",
        ),
        2 => (
            "プログラムがこの音源を使っていますがオフです",
            "プロパティ → サウンドでオンにしてください",
        ),
        _ => (
            "A program is using this sound source but it is off",
            "turn it on in Properties > Sound",
        ),
    };
    write!(w, "{a}: {} — {b}", ch.name())
}

/// FM 음원 엔진 고르기를 소리 코어에 잇는 **단 하나의 자리** (`cur.opll_engine`: [`OPLL_ENGINES`] 번호). MSX-AUDIO 는 엔진이 하나라 할 일이 없다
pub fn apply_engines<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, cur: &Settings) {
    m.dev.set_fm_sinc(true); // FM 칩 → 48 kHz 를 창 사인으로 (끄면 9.0.23 과 같은 직선 보간)
    m.dev.set_music_engine(if cur.opll_engine == Some(1) {
        MusicEngine::Nuked
    } else {
        MusicEngine::Emu2413
    });
}


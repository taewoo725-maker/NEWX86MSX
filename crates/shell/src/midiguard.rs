// made in Kim.T.W. 수정일 : 2026-12-13
//! 코어(일꾼)가 모자란 PC 에서 MIDI 음원을 못 꽂게 하는 **표 하나** (마스터님 2026-12-12 "보통", 2026-12-13 "모든 MIDI 기기에 예외 없이").
//! 꽂게 두고 늦으면 끄기보다, 처음부터 못 고르게 흐리고 까닭("코어가 모자라 쓸 수 없음 (일꾼 N개 필요)")을 알려 준다 (CLAUDE.md 1·2·3번 — MSX 와 소리를 지킴).
//!
//! 기기마다 **일꾼 몇 개를 통째로 쓰나**([`need`])를 정하고, 꽂힌 기기들의 합이 이 PC 가 MIDI 에 줄 수 있는 일꾼 수([`workers_of`])를 넘으면 막는다.
//! 다른 기기가 이미 쓰는 일꾼도 센다 — 하나를 꽂으면 다른 것이 흐려지고, 빼면 다시 살아난다(목록을 열 때마다 다시 셈).
//!
//! | 무게 | 기기 | 일꾼 | 까닭 (맡김 길 `msx_core::msx` 의 칸) |
//! |---|---|---|---|
//! | 가벼움 | GM FM·GM SoundFont·GS 의 SoundFont·MV-30·USB·녹음기 | 0 | 1 초 소리에 25~35 ms — 롬 음원 곁에 얹히거나, 일꾼이 없으면 이 코어에서 |
//! | 롬 | SC-55 계열·SC-88 계열(Pro·SC-880·SK-88Pro·VE-GS Pro·XPGS 포함)·JV-1080·MT-32·CM-32L·CM-64 | 1 | 1 초 소리에 30~160 ms (느린 PC 로 셈하면 한 코어의 10~55 %) — 렌더 일꾼 하나 |
//! | 아주 무거움 | SC-8850·SC-8820·XV-3080 | 2 | SH-2 + XP 두 칩, 1 초 소리에 180~290 ms (느린 PC 로 셈하면 한 코어의 60~100 %) — 렌더 일꾼 + 표본마다 나눠 받는 도우미 일꾼 |
//!
//! 롬 음원 둘(GS 계열 + MT-32)은 일꾼 둘에 나뉘어 돌고(칸 0·칸 2), 아주 무거운 것의 도우미는 그 위에 하나 더(칸 3)라 합이 곧 필요한 일꾼 수다.
//! 예: 일꾼 4 (6 코어 Renoir) = 무엇이든 꽂힘, 일꾼 2 = XV-3080 혼자 또는 롬 둘, 일꾼 1 = 롬 하나, 일꾼 0 = 가벼운 것만.
//!
//! 규칙만 담은 순수 코드 — 꽂는 곳(설정 창 꽂기 목록·GS 기종 목록·꽂기·롬 바꾸기·부팅 때 설정 파일)이 같이 쓴다.
//! MIDI 믹서·전면창 탭은 꽂힌 기기만 보여 주므로(새로 고르는 곳이 아님) 따로 막을 것이 없다.

use msx_core::mididev::{MDK_GS, MDK_MT32, MidiBus};

/// 음원 하나의 무게
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Load {
    /// 소리를 안 만들거나 가벼움 (GM FM·SoundFont, GS 의 SoundFont, USB, 녹음기)
    Light,
    /// 롬 음원 (SC-55 계열·SC-88 계열·MT-32 계열)
    Rom,
    /// 아주 무거운 롬 음원 (SC-8850·SC-8820)
    Huge,
}

/// 기기 하나가 통째로 쓰는 일꾼 수 (위 표)
pub const fn need(l: Load) -> usize {
    match l {
        Load::Light => 0,
        Load::Rom => 1,
        Load::Huge => 2,
    }
}

/// 못 꽂는 까닭: 이 기기까지 꽂으면 모두 합쳐 일꾼이 몇 개 필요한가 (이 PC 가 주는 것보다 많음)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    /// 필요한 일꾼 수 (1 이상)
    pub need: u8,
}

impl Block {
    /// 목록 줄에 적어 두는 번호 (0 = 막히지 않음, 그 밖 = 필요한 일꾼 수)
    pub const fn code(self) -> u8 {
        self.need
    }
    pub const fn from_code(c: u8) -> Option<Block> {
        if c == 0 { None } else { Some(Block { need: c }) }
    }
    /// 알림 문구 (`{}` 자리 = 음원 이름) — "코어가 모자라 쓸 수 없음 (일꾼 N개 필요)"
    pub const fn text(self) -> crate::lang::S {
        use crate::lang::S;
        match self.need {
            0 | 1 => S::MidiNeed1,
            2 => S::MidiNeed2,
            3 => S::MidiNeed3,
            _ => S::MidiNeed4,
        }
    }
}

/// `Sc55Set` 값 가운데 아주 무거운 기종 (5 SC-8850 · 6 SC-8820 · 15 XV-3080 — SH-2 + XP 둘, 1 초 소리에 약 250 ms)
pub fn huge_set(set: u8) -> bool {
    matches!(set, 5 | 6 | 15)
}

/// `Sc55Set` 값 가운데 가벼운 롬 음원 (16 MV-30 — 1 초 소리에 약 35 ms, 일꾼이 없어도 이 코어에서 돌려도 됨)
pub fn light_set(set: u8) -> bool {
    set == 16
}

/// 기계 종류·종류별 설정·GS 기종(`Sc55Set`) 으로 무게를 정한다. GS 는 `opt` 0 = 롬 음원(그 밖은 SoundFont), MT-32 는 늘 롬.
pub fn load_of(kind: u8, opt: u8, set: u8) -> Load {
    match kind {
        MDK_MT32 => Load::Rom,
        MDK_GS if opt == 0 => {
            if huge_set(set) {
                Load::Huge
            } else if light_set(set) {
                Load::Light
            } else {
                Load::Rom
            }
        }
        _ => Load::Light,
    }
}

/// 일꾼 `workers` 개에서, 이미 꽂힌 다른 음원들(`others`) 곁에 `new` 를 꽂을 수 있나. 못 꽂으면 까닭(모두 합쳐 필요한 일꾼 수).
/// 가벼운 기기는 늘 됨 (일꾼이 없으면 이 코어에서 — 1 초 소리에 30 ms 안팎이라 MSX 를 세우지 않음)
pub fn check(workers: usize, others: impl IntoIterator<Item = Load>, new: Load) -> Option<Block> {
    if new == Load::Light {
        return None;
    }
    let total = others.into_iter().map(need).sum::<usize>() + need(new);
    (total > workers).then(|| Block { need: total.min(usize::from(u8::MAX)) as u8 })
}

/// MIDI 음원 계산에 쓸 수 있는 일꾼 수 (`msx_core::msx::MidiSynth` 맡김 길과 같은 조건: 칸 0 = 렌더 일꾼, 칸 2 = 둘째 렌더 일꾼, 칸 3 = 음원 안 도우미 —
/// 칸마다 큰 스택이 있어야 하고, 일꾼 수(`lanes - 1`)를 넘지 않는다)
pub fn workers_of(f: Option<&dyn msx_core::msx::Fork>) -> usize {
    let Some(f) = f else { return 0 };
    let w = f.lanes().saturating_sub(1);
    let slots = [0usize, 2, 3].iter().take_while(|&&s| f.has_slot(s)).count();
    w.min(slots)
}

/// 기계 틀에 꽂힌 기계들의 무게 (`skip` 자리는 뺌 — 그 자리를 바꿀 때)
pub fn loads(bus: &MidiBus, set: u8, skip: Option<usize>) -> impl Iterator<Item = Load> + '_ {
    bus.devs().iter().enumerate().filter(move |&(i, _)| Some(i) != skip).map(move |(_, d)| load_of(d.kind, d.opt, set))
}

/// 기계 틀의 `i` 자리를 `kind`·`opt` 로 두거나(`Some(i)`) 새로 꽂을 때(`None`) 막히나
pub fn check_bus(bus: &MidiBus, workers: usize, set: u8, i: Option<usize>, kind: u8, opt: u8) -> Option<Block> {
    check(workers, loads(bus, set, i), load_of(kind, opt, set))
}

/// 부팅 때: 설정대로 꽂은 기계 가운데 이 PC 에서 못 돌릴 것을 앞에서부터 차례로 뺀다. 처음 뺀 것의 까닭과 종류를 돌려준다 (알림용).
/// 설정 파일의 줄은 그대로라 코어가 넉넉한 PC 로 옮기면 다시 꽂힌다 (MIDI 설정을 바꿔 저장하기 전까지).
pub fn prune(bus: &mut MidiBus, workers: usize, set: u8) -> Option<(Block, u8)> {
    let mut first = None;
    let mut i = 0;
    while i < bus.n {
        let (kind, opt) = (bus.dev[i].kind, bus.dev[i].opt);
        let before = bus.devs()[..i].iter().map(|e| load_of(e.kind, e.opt, set));
        match check(workers, before, load_of(kind, opt, set)) {
            Some(b) => {
                first.get_or_insert((b, kind));
                bus.unplug(i);
            }
            None => i += 1,
        }
    }
    first
}


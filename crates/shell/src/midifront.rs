// made in Kim.T.W. 수정일 : 2026-12-28
//! MIDI 전면창 — MIDI 설정·MIDI 믹서와 별개의 창. 단축키(F9)·메뉴로 열고, 꽂힌 음원마다 탭 하나,
//! 탭을 고르면 그 음원의 전면판이 나온다. 전면판 그림은 USB `Icons\MidiPanel\` 의 PNG (마스터님 그림 `전면패널_900x200`);
//! 없으면 기종 이름만 보인다. F2: SC-55 는 LCD 글자·막대 점 그림을 코어에서 읽어 그리고, 그림 속 견본 값(LCD 글·VOICES 수)은 지운다.
//!
//! 독립 규칙(계획서 3절): 이 창은 MSX 상태를 읽지도 바꾸지도 않는다. 받는 것은 "어떤 음원이 꽂혀 있나" 목록과
//! 음원 코어가 내주는 읽기 전용 값(`GsSynth::panel`)뿐이고, 내보내는 것은 단추 눌림 판(마스크) 하나뿐이다.
//! F3: 그림의 전면 단추를 마우스(누르는 동안 눌림)·키로 누르면 이 창은 "지금 눌린 단추 판" 만 `buttons_step` 으로 내놓고,
//! 부르는 쪽이 그것을 `Msx::midi_buttons` 대기열에 넣는다 (프레임 경계에서 음원에 들어감 — 창은 음원을 직접 만지지 않는다).

use crate::font::Font;
use crate::midimix::DevSound;
use crate::overlay::{BACK, BORDER, Canvas, Key, SEL_BG, SEL_TEXT, TEXT, TITLE_BG, fit};

/// 음원 칸 수 (MIDI 기계 틀의 칸)
pub const MAX: usize = msx_core::mididev::MIDI_DEV_MAX;

/// 전면판 그림 크기 (마스터님 그림 900×200)
pub const PANEL_W: u32 = 900;
pub const PANEL_H: u32 = 200;
const TAB_H: u32 = 28;
const HINT_H: u32 = 22;

/// 전면판 그림이 있는 USB 폴더 (`Icons\MidiPanel\`)
pub const PANEL_DIR: &str = "Icons/MidiPanel/";
/// 그림 한 장이 가질 수 있는 가장 큰 크기 (읽을 때 한도)
pub const PIC_MAX_W: u32 = 920;
pub const PIC_MAX_H: u32 = 290;

/// 점 화면 그림 바이트 수 (한 점 한 비트, 한 줄 20 바이트 × 64 줄)
pub const GFX_BYTES: usize = msx_core::gs::GFX_BYTES;
/// 코어 값을 읽는 주기: 창 반복 두 번에 한 번 (60 Hz 면 30 번/초) — 읽기가 MSX·소리에 짐이 되지 않게
const LIVE_EVERY: u8 = 2;
/// 전면판 그림이 섞이는 바탕 (그림의 투명한 곳)
const PANEL_BG: [u8; 3] = [24, 24, 28];

/// 코어가 내주는 전면판 값의 사본 (`GsSynth::panel`·`voices`·`lcd_bits`). 못 읽는 값은 `None`
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Live {
    /// LCD 윗줄 20 글자 + 16×16 점 그림 (글자 화면이 있는 음원)
    pub text: Option<([u8; 20], [u16; 16])>,
    /// 지금 소리 내는 목소리 수
    pub voices: Option<u8>,
    /// 점 화면 (폭, 높이, 한 점 한 비트 그림): SC-880·SC-8850
    pub gfx: Option<(u8, u8, [u8; GFX_BYTES])>,
    /// 파트 막대 (MT-32 파트 1~8·리듬, 0~127)와 MIDI 표시등 — MT-32·CM-64
    /// 막대 값(앞 `n` 개: MT-32 파트 1~8·리듬 = 9, GM 채널 = 16, 0~127)·막대 수·MIDI 표시등 (2026-12-12)
    pub meter: Option<([u8; 16], u8, bool)>,
    /// 둘째 불: USB MIDI 장치가 있나 / 녹음 중인가 (USB OUT·녹음기 그림, 2026-12-12)
    pub lamp: Option<bool>,
    /// 글자 LCD 두 줄 × 40 과 사용자 글꼴 (JV-1080·XV-3080, `GsSynth::char_lcd`, 2026-12-13)
    pub clcd: Option<msx_core::gs::CharLcd>,
    /// 넓은 점 화면 (MV-30 240×64): (바뀐 횟수, 한 점 한 비트 그림) — 바뀐 횟수가 같으면 `Live` 가 같아 다시 그리지 않는다
    pub wide: Option<(u32, [u8; msx_core::gs::WIDE_BYTES])>,
}

impl Live {
    /// 아무것도 못 읽음
    pub const NONE: Live = Live { text: None, voices: None, gfx: None, meter: None, lamp: None, clcd: None, wide: None };
}

impl Default for Live {
    fn default() -> Self {
        Self::NONE
    }
}

/// 탭 이름 (음원 종류별 짧은 이름)
pub fn tab_name(s: DevSound) -> &'static str {
    match s {
        DevSound::None => "--",
        DevSound::Fm => "GM FM",
        DevSound::Sf2 => "GM SoundFont",
        DevSound::Mt32 => "MT-32",
        DevSound::Sc55 => "SC-55",
        DevSound::Sc88 => "SC-88",
        DevSound::Sc88Pro => "SC-88Pro",
        DevSound::Sc8850 => "SC-8850",
        DevSound::Sc8820 => "SC-8820",
        DevSound::Sc880 => "SC-880",
        DevSound::Sk88Pro => "SK-88Pro",
        DevSound::VeGsPro => "VE-GS Pro",
        DevSound::Xpgs => "XPGS",
        DevSound::Sc155 => "SC-155",
        DevSound::Sc55St => "SC-55ST",
        DevSound::ScB55 => "SC-B55",
        DevSound::Scc1a => "SCC-1A",
        DevSound::Jv1080 => "JV-1080",
        DevSound::Xv3080 => "XV-3080",
        DevSound::Mv30 => "MV-30",
        DevSound::Cm64 => "CM-64",
        DevSound::UsbOut => "USB MIDI",
        DevSound::MidRec => "MIDI REC",
        DevSound::Cm32l => "CM-32L",
        DevSound::Sc55Mk1 => "SC-55",
    }
}

/// LCD 한 줄 20 글자 (넘치면 자름, 모자라면 빈칸)
pub fn text20(args: core::fmt::Arguments<'_>) -> [u8; 20] {
    struct W([u8; 20], usize);
    impl core::fmt::Write for W {
        fn write_str(&mut self, s: &str) -> core::fmt::Result {
            for &b in s.as_bytes() {
                if self.1 < 20 {
                    self.0[self.1] = b;
                    self.1 += 1;
                }
            }
            Ok(())
        }
    }
    let mut w = W([b' '; 20], 0);
    let _ = core::fmt::write(&mut w, args);
    w.0
}

/// 음원 없는 기계(USB OUT·녹음기)의 채널 불: 칸마다 채널 Note On 수가 바뀌면 그 채널을 가득, 아니면 프레임마다 줄임. MIDI 불은 받은 바이트 수가 바뀌면 잠깐
#[derive(Clone, Copy, Debug, Default)]
pub struct IoAct {
    on: [[u16; 16]; MAX],
    bytes: [u32; MAX],
    pub act: [[u8; 16]; MAX],
    led: [u8; MAX],
}

impl IoAct {
    /// 한 프레임: 칸 `i` 의 지금 Note On 수·받은 바이트 수
    pub fn step(&mut self, i: usize, ch_on: &[u16; 16], bytes: u32) {
        if i >= MAX {
            return;
        }
        for c in 0..16 {
            self.act[i][c] = if ch_on[c] != self.on[i][c] { 127 } else { self.act[i][c] - self.act[i][c] / 8 - u8::from(self.act[i][c] > 0 && self.act[i][c] < 8) };
        }
        self.on[i] = *ch_on;
        self.led[i] = if bytes != self.bytes[i] { 6 } else { self.led[i].saturating_sub(1) };
        self.bytes[i] = bytes;
    }

    /// 칸 `i` 의 MIDI 불
    pub fn led(&self, i: usize) -> bool {
        i < MAX && self.led[i] > 0
    }
}

/// 전면판 그림 파일 이름 (`Icons\MidiPanel\` 안). 그림이 없는 음원(GM FM·SoundFont)은 `None`
pub fn panel_file(s: DevSound) -> Option<&'static str> {
    Some(match s {
        DevSound::Mt32 => "X86MIDI_01_MT32.png",
        DevSound::Cm64 => "X86MIDI_03_CM64.png",
        DevSound::Cm32l => "X86MIDI_02_CM32L.png",
        DevSound::Sc55Mk1 => "X86MIDI_04_SC55.png",
        DevSound::Sc55 => "X86MIDI_05_SC55mk2.png",
        DevSound::Sc88 => "X86MIDI_06_SC88.png",
        DevSound::Sc88Pro => "X86MIDI_07_SC88Pro.png",
        DevSound::Sc8850 => "X86MIDI_09_SC8850.png",
        DevSound::Sc8820 => "X86MIDI_08_SC8820.png",
        DevSound::Sc880 => "X86MIDI_11_SC880.png",
        DevSound::Sk88Pro => "X86MIDI_12_SK88Pro.png",
        DevSound::VeGsPro => "X86MIDI_13_VEGSPro.png",
        DevSound::Xpgs => "X86MIDI_14_XPGS.png",
        DevSound::Sc155 => "X86MIDI_15_SC155.png",
        DevSound::Sc55St => "X86MIDI_16_SC55ST.png",
        DevSound::ScB55 => "X86MIDI_17_SCB55.png",
        DevSound::Scc1a => "X86MIDI_18_SCC1A.png",
        DevSound::Jv1080 => "X86MIDI_20_JV1080.png",
        DevSound::Xv3080 => "X86MIDI_21_XV3080.png",
        DevSound::Mv30 => "X86MIDI_19_MV30.png",
        DevSound::Fm => "X86MIDI_22_GMFM.png",
        DevSound::Sf2 => "X86MIDI_23_GMSF.png",
        DevSound::UsbOut => "X86MIDI_24_USBOUT.png",
        DevSound::MidRec => "X86MIDI_25_MIDREC.png",
        DevSound::None => return None,
    })
}

/// 음원 칸별 종류에서 비어 있지 않은 것만 모은다 → (목록, 개수)
/// GS 기종 번호(`Sc55Set`) → 전면창 음원 종류 (롬을 읽는 동안 탭을 미리 보이려고 — 읽고 나면 음원이 알려 주는 기종 이름을 따름)
pub fn gs_of_set(set: u8) -> DevSound {
    match set {
        2 => DevSound::Sc55Mk1,
        3 => DevSound::Sc88,
        4 => DevSound::Sc88Pro,
        5 => DevSound::Sc8850,
        6 => DevSound::Sc8820,
        7 => DevSound::Sc880,
        8 => DevSound::Sk88Pro,
        9 => DevSound::Xpgs,
        10 => DevSound::Sc155,
        11 => DevSound::Sc55St,
        12 => DevSound::ScB55,
        13 => DevSound::Scc1a,
        14 => DevSound::Jv1080,
        15 => DevSound::Xv3080,
        16 => DevSound::Mv30,
        _ => DevSound::Sc55,
    }
}

pub fn plugged(sound: [DevSound; MAX]) -> ([DevSound; MAX], usize) {
    let mut kinds = [DevSound::None; MAX];
    let mut n = 0;
    for s in sound {
        if s != DevSound::None {
            kinds[n] = s;
            n += 1;
        }
    }
    (kinds, n)
}

/// 음원 고르기 상자의 한 칸 (마스터님 2026-12-28: 전면창에서 바로 음원을 고름)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickSyn {
    /// GS 롬 기종 (`Sc55Set` 번호: 1 SC-55mkII · 2 SC-55 · 3.. [`gs_of_set`])
    Gs(u8),
    /// 그 밖의 기계 (`mididev::MDK_*`, 종류별 설정 `opt`)
    Kind(u8, u8),
    /// 이 자리의 음원을 뺀다
    Unplug,
}

/// 고르기 상자의 칸: 세 줄기 × 여덟 줄 (`None` = 빈 칸). 칸 번호 = 줄기 × 8 + 줄
pub const PICK_ROWS: usize = 8;
pub const PICK_CELLS: usize = 24;
pub const PICK: [Option<PickSyn>; PICK_CELLS] = {
    use PickSyn::{Gs, Kind, Unplug};
    use msx_core::mididev::{MDK_GM, MDK_MT32, MDK_USB};
    [
        Some(Gs(1)), Some(Gs(2)), Some(Gs(3)), Some(Gs(4)), Some(Gs(5)), Some(Gs(6)), Some(Gs(7)), Some(Gs(8)),
        Some(Gs(9)), Some(Gs(10)), Some(Gs(11)), Some(Gs(12)), Some(Gs(13)), Some(Gs(14)), Some(Gs(15)), Some(Gs(16)),
        // MT-32 계열은 기계 설정으로 가른다: 0 MT-32 · 1 CM-32L · 2 CM-64 (CM-32L + CM-32P, 2026-12-28)
        Some(Kind(MDK_MT32, 0)), Some(Kind(MDK_MT32, 1)), Some(Kind(MDK_MT32, 2)), Some(Kind(MDK_GM, 0)), Some(Kind(MDK_GM, 1)), Some(Kind(MDK_USB, 0)), None, Some(Unplug),
    ]
};

/// 고르기 상자에 보이는 이름
pub fn pick_name(p: PickSyn) -> &'static str {
    use msx_core::mididev::{MDK_GM, MDK_MT32, MDK_USB};
    match p {
        PickSyn::Gs(1) => "SC-55mkII",
        PickSyn::Gs(2) => "SC-55",
        PickSyn::Gs(set) => tab_name(gs_of_set(set)),
        PickSyn::Kind(MDK_MT32, 0) => "MT-32",
        PickSyn::Kind(MDK_MT32, 2) => "CM-64",
        PickSyn::Kind(MDK_MT32, _) => "CM-32L",
        PickSyn::Kind(MDK_GM, 0) => "GM SoundFont",
        PickSyn::Kind(MDK_GM, _) => "GM FM",
        PickSyn::Kind(MDK_USB, _) => "USB MIDI",
        PickSyn::Kind(..) => "MIDI",
        PickSyn::Unplug => crate::browse_ui::pick("빼기", "Remove", "外す"),
    }
}

/// 그 칸이 지금 탭의 음원인가 (초록 점)
fn pick_is(p: PickSyn, s: DevSound) -> bool {
    use msx_core::mididev::{MDK_GM, MDK_MT32, MDK_USB};
    match p {
        PickSyn::Gs(1) => s == DevSound::Sc55,
        PickSyn::Gs(set) => s == gs_of_set(set),
        PickSyn::Kind(MDK_MT32, 0) => s == DevSound::Mt32,
        PickSyn::Kind(MDK_MT32, 2) => s == DevSound::Cm64,
        PickSyn::Kind(MDK_MT32, _) => s == DevSound::Cm32l,
        PickSyn::Kind(MDK_GM, 0) => s == DevSound::Sf2,
        PickSyn::Kind(MDK_GM, _) => s == DevSound::Fm,
        PickSyn::Kind(MDK_USB, _) => s == DevSound::UsbOut,
        _ => false,
    }
}

/// 전면 단추 한 칸: 그림 좌표 사각형 `(x, y, 폭, 높이)` 와 코어 단추 번호. 왼쪽 반을 누르면 `l`, 오른쪽 반을 누르면 `r` (◀▶ 쌍).
/// 한 개짜리 단추는 `l == r`. `mark` 는 그림에 ◀▶ 표시가 없어서 창이 작은 화살표를 덧그리는 단추.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Btn {
    pub x: u16,
    pub y: u16,
    pub w: u16,
    pub h: u16,
    pub name: &'static str,
    pub l: u8,
    pub r: u8,
    pub mark: bool,
}

const fn btn((x, y, w, h): (u16, u16, u16, u16), name: &'static str, l: u8, r: u8, mark: bool) -> Btn {
    Btn { x, y, w, h, name, l, r, mark }
}

impl Btn {
    /// 한 개짜리인가
    pub fn single(&self) -> bool {
        self.l == self.r
    }

    /// 그림 점 `(px, py)` 가 이 단추 안인가 → 맞으면 눌릴 코어 단추 번호 (쌍이면 왼쪽 반 `l`·오른쪽 반 `r`)
    pub fn hit(&self, px: i32, py: i32) -> Option<u8> {
        let (x, y, w, h) = (i32::from(self.x), i32::from(self.y), i32::from(self.w), i32::from(self.h));
        if px < x || py < y || px >= x + w || py >= y + h {
            return None;
        }
        Some(if px < x + w / 2 { self.l } else { self.r })
    }
}

/// SC-55 계열 단추 번호 (코어 `sc55::button` — SC-88 계열도 같은 번호표를 쓴다: 진짜 롬으로 확인, 시험 `sc88_*`)
mod bits {
    use msx_core::sc55::button as sb;
    pub const INST_L: u8 = sb::INST_L as u8;
    pub const INST_R: u8 = sb::INST_R as u8;
    pub const MUTE: u8 = sb::INST_MUTE as u8;
    pub const ALL: u8 = sb::INST_ALL as u8;
    pub const MIDI_CH_L: u8 = sb::MIDI_CH_L as u8;
    pub const MIDI_CH_R: u8 = sb::MIDI_CH_R as u8;
    pub const CHORUS_L: u8 = sb::CHORUS_L as u8;
    pub const CHORUS_R: u8 = sb::CHORUS_R as u8;
    pub const PAN_L: u8 = sb::PAN_L as u8;
    pub const PAN_R: u8 = sb::PAN_R as u8;
    pub const PART_R: u8 = sb::PART_R as u8;
    pub const KEY_SHIFT_L: u8 = sb::KEY_SHIFT_L as u8;
    pub const KEY_SHIFT_R: u8 = sb::KEY_SHIFT_R as u8;
    pub const REVERB_L: u8 = sb::REVERB_L as u8;
    pub const REVERB_R: u8 = sb::REVERB_R as u8;
    pub const LEVEL_L: u8 = sb::LEVEL_L as u8;
    pub const LEVEL_R: u8 = sb::LEVEL_R as u8;
    pub const PART_L: u8 = sb::PART_L as u8;
    /// SC-88 의 SC-55 MAP 단추 (코어 `pro_button::SC55_MAP`)
    pub const MAP: u8 = msx_core::sc88::pro::pro_button::SC55_MAP;
    /// SC-88Pro 의 SC-88 MAP 단추 · SC-88 의 EQ 단추 (같은 자리 1 번 — 88emu·P256 표)
    pub const SC88_MAP: u8 = msx_core::sc88::pro::pro_button::SC88_MAP;
    pub const EQ: u8 = msx_core::sc88::pro::pro_button::EQ;
    /// SC-88 · SC-88Pro 의 SELECT (코어 `pro_button::SELECT`)
    pub const SELECT: u8 = msx_core::sc88::pro::pro_button::SELECT;
    /// SC-88 · SC-88Pro 아래 줄 흔들단추·PREVIEW (코어 `pro_button`, 2026-12-12 진짜 롬으로 확인)
    pub const EFX: u8 = msx_core::sc88::pro::pro_button::EFX;
    pub const LOW2_L: u8 = msx_core::sc88::pro::pro_button::LOW2_L;
    pub const LOW2_R: u8 = msx_core::sc88::pro::pro_button::LOW2_R;
    pub const LOW3_L: u8 = msx_core::sc88::pro::pro_button::LOW3_L;
    pub const LOW3_R: u8 = msx_core::sc88::pro::pro_button::LOW3_R;
    pub const LOW4_L: u8 = msx_core::sc88::pro::pro_button::LOW4_L;
    pub const LOW4_R: u8 = msx_core::sc88::pro::pro_button::LOW4_R;
    pub const PREVIEW: u8 = msx_core::sc88::pro::pro_button::PREVIEW;
}

/// SC-55 · SC-55mkII 그림 (SC-55ST 는 코어에서 단추가 안 먹어 뺌): 사각 단추 열 개(48×22) — 위줄 PAN … MIDI CH, 아래줄 ALL … LEVEL. 키보드로 고르는 차례는 실물 패널 차례
static SC55_BTNS: [Btn; 10] = [
    btn((620, 108, 48, 22), "PART", bits::PART_L, bits::PART_R, true),
    btn((680, 108, 48, 22), "INSTRUMENT", bits::INST_L, bits::INST_R, true),
    btn((740, 108, 48, 22), "LEVEL", bits::LEVEL_L, bits::LEVEL_R, true),
    btn((500, 52, 48, 22), "PAN", bits::PAN_L, bits::PAN_R, true),
    btn((560, 52, 48, 22), "REVERB", bits::REVERB_L, bits::REVERB_R, true),
    btn((620, 52, 48, 22), "CHORUS", bits::CHORUS_L, bits::CHORUS_R, true),
    btn((680, 52, 48, 22), "KEY SHIFT", bits::KEY_SHIFT_L, bits::KEY_SHIFT_R, true),
    btn((740, 52, 48, 22), "MIDI CH", bits::MIDI_CH_L, bits::MIDI_CH_R, true),
    btn((500, 108, 48, 22), "ALL", bits::ALL, bits::ALL, false),
    btn((560, 108, 48, 22), "MUTE", bits::MUTE, bits::MUTE, false),
];

/// SC-88 · SC-88Pro 그림: 오른쪽 둥근 단추 셋(ALL·MUTE·MAP)과 ◀▶ 흔들단추 여덟(왼쪽 줄 PART·LEVEL·REVERB·KEY SHIFT, 오른쪽 줄 INSTRUMENT·PAN·CHORUS·MIDI CH),
/// 아래 줄 흔들단추 넷(EFX / USER INST·SELECT, EFX TYPE, EFX PARAM, EFX VALUE)과 왼쪽 PREVIEW — 2026-12-12 진짜 롬으로 번호 확인 (코어 `pro_button`).
/// 두 기종은 MAP 단추만 다르다: SC-88 그림은 "SC-55 MAP"(2) 과 작은 빨간 EQ(1), SC-88Pro 그림은 "SC-88 MAP"(1) — 88emu `sc88types.h`·`sc88pro.h` 표, Nuked-SC55-P256 과 같음
static SC88_BTNS: [Btn; 17] = [
    btn((666, 23, 74, 17), "PART", bits::PART_L, bits::PART_R, false),
    btn((800, 23, 74, 17), "INSTRUMENT", bits::INST_L, bits::INST_R, false),
    btn((666, 55, 74, 17), "LEVEL", bits::LEVEL_L, bits::LEVEL_R, false),
    btn((800, 55, 74, 17), "PAN", bits::PAN_L, bits::PAN_R, false),
    btn((666, 87, 74, 17), "REVERB", bits::REVERB_L, bits::REVERB_R, false),
    btn((800, 87, 74, 17), "CHORUS", bits::CHORUS_L, bits::CHORUS_R, false),
    btn((666, 119, 74, 17), "KEY SHIFT", bits::KEY_SHIFT_L, bits::KEY_SHIFT_R, false),
    btn((800, 119, 74, 17), "MIDI CH", bits::MIDI_CH_L, bits::MIDI_CH_R, false),
    btn((580, 28, 24, 24), "ALL", bits::ALL, bits::ALL, false),
    btn((580, 66, 24, 24), "MUTE", bits::MUTE, bits::MUTE, false),
    btn((580, 104, 24, 24), "SC-55 MAP", bits::MAP, bits::MAP, false),
    btn((584, 146, 16, 16), "EQ", bits::EQ, bits::EQ, false),
    btn((490, 168, 82, 15), "EFX / SELECT", bits::EFX, bits::SELECT, false),
    btn((590, 168, 82, 15), "EFX TYPE", bits::LOW2_L, bits::LOW2_R, false),
    btn((690, 168, 82, 15), "EFX PARAM", bits::LOW3_L, bits::LOW3_R, false),
    btn((790, 168, 82, 15), "EFX VALUE", bits::LOW4_L, bits::LOW4_R, false),
    btn((164, 108, 24, 24), "PREVIEW", bits::PREVIEW, bits::PREVIEW, false),
];

/// SC-88Pro 그림 (SC-88 과 같은 자리, MAP 단추 = SC-88 MAP, EQ 단추 없음)
static PRO_BTNS: [Btn; 16] = [
    btn((666, 23, 74, 17), "PART", bits::PART_L, bits::PART_R, false),
    btn((800, 23, 74, 17), "INSTRUMENT", bits::INST_L, bits::INST_R, false),
    btn((666, 55, 74, 17), "LEVEL", bits::LEVEL_L, bits::LEVEL_R, false),
    btn((800, 55, 74, 17), "PAN", bits::PAN_L, bits::PAN_R, false),
    btn((666, 87, 74, 17), "REVERB", bits::REVERB_L, bits::REVERB_R, false),
    btn((800, 87, 74, 17), "CHORUS", bits::CHORUS_L, bits::CHORUS_R, false),
    btn((666, 119, 74, 17), "KEY SHIFT", bits::KEY_SHIFT_L, bits::KEY_SHIFT_R, false),
    btn((800, 119, 74, 17), "MIDI CH", bits::MIDI_CH_L, bits::MIDI_CH_R, false),
    btn((580, 28, 24, 24), "ALL", bits::ALL, bits::ALL, false),
    btn((580, 66, 24, 24), "MUTE", bits::MUTE, bits::MUTE, false),
    btn((580, 104, 24, 24), "SC-88 MAP", bits::SC88_MAP, bits::SC88_MAP, false),
    btn((490, 168, 82, 15), "EFX / SELECT", bits::EFX, bits::SELECT, false),
    btn((590, 168, 82, 15), "EFX TYPE", bits::LOW2_L, bits::LOW2_R, false),
    btn((690, 168, 82, 15), "EFX PARAM", bits::LOW3_L, bits::LOW3_R, false),
    btn((790, 168, 82, 15), "EFX VALUE", bits::LOW4_L, bits::LOW4_R, false),
    btn((164, 108, 24, 24), "PREVIEW", bits::PREVIEW, bits::PREVIEW, false),
];

/// SK-88Pro 그림: 같은 흔들단추 여덟에 둥근 단추 ALL·MAP (코어 `sk_button` 번호표 — 진짜 롬으로 확인: 시험 `sk88pro_*`). 글자 판은 SC-88 계열과 같다.
/// 흔들단추의 `l`·`r` 은 코어가 줄마다 따로 정한 번호 (PART 12·8, LEVEL 13·9, REVERB 14·10, KEY SHIFT 15·11, INSTRUMENT 20·16, PAN 21·17, CHORUS 22·18, MIDI CH 23·19).
/// MUTE 는 5 (2026-12-12 진짜 롬으로 확인), 그림의 "SC-88 MAP" 은 7 (88emu `sc88pro.h` — 6 은 SC-55 MAP). SK-88Pro 매트릭스에는 PREVIEW 가 없다 (88emu 표)
static SK_BTNS: [Btn; 11] = [
    btn((666, 20, 74, 17), "PART", 12, 8, false),
    btn((800, 20, 74, 17), "INSTRUMENT", 20, 16, false),
    btn((666, 52, 74, 17), "LEVEL", 13, 9, false),
    btn((800, 52, 74, 17), "PAN", 21, 17, false),
    btn((666, 84, 74, 17), "REVERB", 14, 10, false),
    btn((800, 84, 74, 17), "CHORUS", 22, 18, false),
    btn((666, 116, 74, 17), "KEY SHIFT", 15, 11, false),
    btn((800, 116, 74, 17), "MIDI CH", 23, 19, false),
    btn((581, 23, 22, 22), "ALL", 4, 4, false),
    btn((581, 59, 22, 22), "MUTE", 5, 5, false),
    btn((581, 95, 22, 22), "SC-88 MAP", 7, 7, false),
];

/// SC-880 그림: 그림은 SC-88 계열과 같은 판이지만 실물 SC-880 은 단추가 다르다 — 그림의 칸마다 실물 단추를 하나씩 붙인다 (2026-12-12, 번호는 코어 `sc880_button` =
/// 88emu `sc88pro.h` 표. Nuked-SC55-P256 은 SC-880 을 안 돌려 88emu 를 따름). 이름은 실물 단추 이름이라 아래 안내 줄에 그대로 보인다.
/// 다이얼은 INSTRUMENT 칸 −/+ (88emu 도 다이얼 한 칸 = INC·DEC 스위치를 잠깐 누름). 실물 단추 22 개가 모두 들어감, EFX TYPE·PARAM·VALUE 칸은 비움
static SC880_BTNS: [Btn; 13] = {
    use msx_core::sc88::pro::sc880_button as k;
    [
        btn((666, 23, 74, 17), "PART", k::PART_L, k::PART_R, false),
        btn((800, 23, 74, 17), "DIAL - / +", k::DIAL_DEC, k::DIAL_INC, false),
        btn((666, 55, 74, 17), "LEFT / RIGHT", k::LEFT, k::RIGHT, false),
        btn((800, 55, 74, 17), "DOWN / UP", k::DOWN, k::UP, false),
        btn((666, 87, 74, 17), "TONE / RHYTHM", k::TONE, k::RHYTHM, false),
        btn((800, 87, 74, 17), "PATCH / PERF", k::PATCH, k::PERF, false),
        btn((666, 119, 74, 17), "EDIT / MFX", k::EDIT, k::MFX, false),
        btn((800, 119, 74, 17), "SYSTEM / UTILITY", k::SYSTEM, k::UTILITY, false),
        btn((580, 28, 24, 24), "INFO", k::INFO, k::INFO, false),
        btn((580, 66, 24, 24), "WRITE", k::WRITE, k::WRITE, false),
        btn((580, 104, 24, 24), "DIAL PUSH", k::DIAL_PUSH, k::DIAL_PUSH, false),
        btn((490, 168, 82, 15), "EXIT / ENTER", k::EXIT, k::ENTER, false),
        btn((164, 108, 24, 24), "PREVIEW", k::PREVIEW, k::PREVIEW, false),
    ]
};

/// SC-8850 그림: 오른쪽 둥근 단추 3×3 과 아래 줄 다섯, 큰 VALUE 다이얼, 그림 아래 둥근 다섯(F1~F4·INST MAP), 왼쪽 PREVIEW (2026-12-12).
/// 번호는 코어 `sc8850::board::Button` 순서 = 88emu `sc8850.h` (Nuked-SC55-P256 과 같음): 0 EDIT, 1·2 PART ◀▶, 3 DRUM, 4 VARIATION, 5 INSTRUMENT,
/// 6 EFFECTS, 7 EXIT, 8 ENTER, 9 SHIFT, 10 SOLO, 11 MUTE, 12·13 DEC·INC, 14~17 F1~F4, 18 INST MAP, 19 VALUE 누르기, 20 PREVIEW.
/// VALUE 다이얼은 왼쪽 반 = 한 칸 −, 오른쪽 반 = 한 칸 + (코어 `sc8850::synth::ENC_DEC`·`ENC_INC` 비트 — 새로 누를 때마다 한 칸), 가운데 = 누르기
static SC8850_BTNS: [Btn; 22] = {
    use msx_core::sc8850::synth::{ENC_DEC, ENC_INC};
    [
        btn((594, 26, 20, 20), "EDIT", 0, 0, false),
        btn((648, 26, 20, 20), "PART ◀", 1, 1, false),
        btn((702, 26, 20, 20), "PART ▶", 2, 2, false),
        btn((594, 60, 20, 20), "DRUM", 3, 3, false),
        btn((648, 60, 20, 20), "VARIATION", 4, 4, false),
        btn((702, 60, 20, 20), "INSTRUMENT", 5, 5, false),
        btn((594, 94, 20, 20), "EFFECTS", 6, 6, false),
        btn((648, 94, 20, 20), "EXIT", 7, 7, false),
        btn((702, 94, 20, 20), "ENTER", 8, 8, false),
        btn((594, 128, 20, 20), "SHIFT", 9, 9, false),
        btn((648, 128, 20, 20), "SOLO", 10, 10, false),
        btn((702, 128, 20, 20), "MUTE", 11, 11, false),
        btn((756, 128, 20, 20), "DEC", 12, 12, false),
        btn((810, 128, 20, 20), "INC", 13, 13, false),
        btn((822, 68, 20, 20), "VALUE PUSH", 19, 19, false),
        btn((796, 42, 72, 72), "VALUE", ENC_DEC, ENC_INC, false),
        btn((289, 165, 22, 22), "F1", 14, 14, false),
        btn((353, 165, 22, 22), "F2", 15, 15, false),
        btn((417, 165, 22, 22), "F3", 16, 16, false),
        btn((481, 165, 22, 22), "F4", 17, 17, false),
        btn((545, 165, 22, 22), "INST MAP", 18, 18, false),
        btn((164, 108, 24, 24), "PREVIEW", 20, 20, false),
    ]
};

/// SC-8820 그림: 실물 단추는 둘 — 왼쪽 INST MAP(램프 단추)과 오른쪽 작은 둥근 손잡이 = VOLUME 누르기(견본 음, PREVIEW). 번호는 코어
/// `sc8820::synth::BTN_INST_MAP`·`BTN_VOLUME_PUSH` = 88emu `sc8820.cpp` (2026-12-12). 그림 아래 PART·PROGRAM·BANK 흔들단추는 실물에 없어 비움
static SC8820_BTNS: [Btn; 2] = {
    use msx_core::sc8820::synth::{BTN_INST_MAP as M, BTN_VOLUME_PUSH as V};
    [btn((202, 64, 20, 20), "INST MAP", M, M, false), btn((812, 50, 32, 32), "PREVIEW (VOLUME PUSH)", V, V, false)]
};

/// MT-32 그림: PART 1~5·RHYTHM 사각 단추와 SOUND GROUP·SOUND·VOLUME·MASTER VOLUME. Munt 에는 펌웨어가 없어 코어 `mt32::panel` 이 실물 단추가 하는 일을
/// 흉내 낸다 (2026-12-12). 넓은 네 단추는 왼쪽 반 = −, 오른쪽 반 = + (음색 묶음 A·B·I·R, 음색 번호, 고른 파트 음량, 전체 음량). 번호는 `mt32::panel::bit`
/// (+ 쪽은 88emu MT-32 번호와 같음). 오른쪽 손잡이는 GAIN 그대로. CM-32L·CM-64 는 실물에도 앞면 단추가 없다
static MT32_BTNS: [Btn; 10] = {
    use msx_core::mt32::panel::bit as k;
    [
        btn((486, 54, 26, 20), "PART 1", k::PART1, k::PART1, false),
        btn((518, 54, 26, 20), "PART 2", k::PART2, k::PART2, false),
        btn((550, 54, 26, 20), "PART 3", k::PART3, k::PART3, false),
        btn((486, 88, 26, 20), "PART 4", k::PART4, k::PART4, false),
        btn((518, 88, 26, 20), "PART 5", k::PART5, k::PART5, false),
        btn((550, 88, 26, 20), "RHYTHM", k::RHYTHM, k::RHYTHM, false),
        btn((622, 60, 72, 26), "SOUND GROUP - / +", k::GROUP_DOWN, k::GROUP_UP, false),
        btn((622, 104, 72, 26), "SOUND - / +", k::SOUND_DOWN, k::SOUND_UP, false),
        btn((716, 60, 62, 26), "VOLUME - / +", k::VOL_DOWN, k::VOL_UP, false),
        btn((716, 104, 62, 26), "MASTER VOLUME - / +", k::MASTER_DOWN, k::MASTER_UP, false),
    ]
};

/// JV-1080 그림: 아래 여섯 단추(PATCH·RHYTHM·PERFORM·UTILITY·EDIT·WRITE), 오른쪽 숫자 단추 1~8, SETUP ▶. 번호는 코어 `jv1080::synth::btn`,
/// 앞면 스위치 행렬 코드는 `jv1080::synth::KEY_OF` (2026-12-13 PC 시험으로 LCD 를 읽어 찾음). 그림 좌표는 PNG 에서 잰 값
static JV_BTNS: [Btn; 15] = {
    use msx_core::jv1080::synth::btn as k;
    const fn row(i: u16) -> (u16, u16, u16, u16) {
        (192 + i * 62, 157, 51, 20)
    }
    const fn num(i: u16) -> (u16, u16, u16, u16) {
        (602 + i * 34, 105, 25, 18)
    }
    [
        btn(row(0), "PATCH", k::PATCH, k::PATCH, false),
        btn(row(1), "RHYTHM", k::RHYTHM, k::RHYTHM, false),
        btn(row(2), "PERFORM", k::PERFORM, k::PERFORM, false),
        btn(row(3), "UTILITY", k::UTILITY, k::UTILITY, false),
        btn(row(4), "EDIT", k::EDIT, k::EDIT, false),
        btn(row(5), "WRITE (ENTER)", k::WRITE, k::WRITE, false),
        btn(num(0), "1 (TONE 1)", k::NUM1, k::NUM1, false),
        btn(num(1), "2 (TONE 2)", k::NUM1 + 1, k::NUM1 + 1, false),
        btn(num(2), "3 (TONE 3)", k::NUM1 + 2, k::NUM1 + 2, false),
        btn(num(3), "4 (TONE 4)", k::NUM1 + 3, k::NUM1 + 3, false),
        btn(num(4), "5 (CURSOR <)", k::NUM1 + 4, k::NUM1 + 4, false),
        btn(num(5), "6 (CURSOR >)", k::NUM1 + 5, k::NUM1 + 5, false),
        btn(num(6), "7 (VALUE -)", k::NUM1 + 6, k::NUM1 + 6, false),
        btn(num(7), "8 (VALUE +)", k::NUM1 + 7, k::NUM1 + 7, false),
        btn((782, 161, 87, 23), "SETUP (SYSTEM)", k::SETUP, k::SETUP, false),
    ]
};

/// XV-3080 그림: JV-1080 그림과 같은 자리의 단추 열다섯 (PATCH·RHYTHM·PERFORM·UTILITY·EDIT·WRITE·숫자 1~8·SETUP ▶). 번호는 JV 와 같은 `btn`,
/// 앞면 스위치 행렬 코드는 `xv3080::synth::KEY_OF` (2026-12-13 PC 시험으로 진짜 롬의 LCD 를 읽어 찾음). 그림 좌표는 JV-1080 그림과 같다 (PNG 에서 견줌)
static XV_BTNS: [Btn; 15] = {
    use msx_core::xv3080::synth::btn as k;
    const fn row(i: u16) -> (u16, u16, u16, u16) {
        (192 + i * 62, 157, 51, 20)
    }
    const fn num(i: u16) -> (u16, u16, u16, u16) {
        (602 + i * 34, 105, 25, 18)
    }
    [
        btn(row(0), "PATCH", k::PATCH, k::PATCH, false),
        btn(row(1), "RHYTHM", k::RHYTHM, k::RHYTHM, false),
        btn(row(2), "PERFORM", k::PERFORM, k::PERFORM, false),
        btn(row(3), "UTILITY", k::UTILITY, k::UTILITY, false),
        btn(row(4), "EDIT (TVA)", k::EDIT, k::EDIT, false),
        btn(row(5), "WRITE (ENTER)", k::WRITE, k::WRITE, false),
        btn(num(0), "1 (TONE 1)", k::NUM1, k::NUM1, false),
        btn(num(1), "2 (TONE 2)", k::NUM1 + 1, k::NUM1 + 1, false),
        btn(num(2), "3 (TONE 3)", k::NUM1 + 2, k::NUM1 + 2, false),
        btn(num(3), "4 (TONE 4)", k::NUM1 + 3, k::NUM1 + 3, false),
        btn(num(4), "5 (CURSOR <)", k::NUM1 + 4, k::NUM1 + 4, false),
        btn(num(5), "6 (CURSOR >)", k::NUM1 + 5, k::NUM1 + 5, false),
        btn(num(6), "7 (VALUE -)", k::NUM1 + 6, k::NUM1 + 6, false),
        btn(num(7), "8 (VALUE +)", k::NUM1 + 7, k::NUM1 + 7, false),
        btn((782, 161, 87, 23), "SETUP (SYSTEM)", k::SETUP, k::SETUP, false),
    ]
};

/// MV-30 그림: LCD 아래 F1~F4, 숫자판 1~9·0·`.`(EXIT)·ENT, REW(마디 −)·FF(마디 +)·STOP·PLAY·REC. 번호는 코어 `mv30::synth::btn`,
/// 앞면 스위치는 `mv30::synth::KEY_OF`. 그림 좌표는 PNG 에서 단추 색 덩어리를 찾아 잰 값 (2026-12-13)
static MV_BTNS: [Btn; 21] = {
    use msx_core::mv30::synth::btn as k;
    const fn f(i: u16) -> (u16, u16, u16, u16) {
        (187 + i * 92, 156, 74, 19)
    }
    const fn pad(col: u16, row: u16) -> (u16, u16, u16, u16) {
        (591 + col * 46, 31 + row * 30, 36, 19)
    }
    [
        btn(f(0), "F1", k::F1, k::F1, false),
        btn(f(1), "F2", k::F1 + 1, k::F1 + 1, false),
        btn(f(2), "F3", k::F1 + 2, k::F1 + 2, false),
        btn(f(3), "F4", k::F1 + 3, k::F1 + 3, false),
        btn(pad(0, 0), "1", k::NUM1, k::NUM1, false),
        btn(pad(1, 0), "2", k::NUM1 + 1, k::NUM1 + 1, false),
        btn(pad(2, 0), "3", k::NUM1 + 2, k::NUM1 + 2, false),
        btn(pad(0, 1), "4", k::NUM1 + 3, k::NUM1 + 3, false),
        btn(pad(1, 1), "5", k::NUM1 + 4, k::NUM1 + 4, false),
        btn(pad(2, 1), "6", k::NUM1 + 5, k::NUM1 + 5, false),
        btn(pad(0, 2), "7", k::NUM1 + 6, k::NUM1 + 6, false),
        btn(pad(1, 2), "8", k::NUM1 + 7, k::NUM1 + 7, false),
        btn(pad(2, 2), "9", k::NUM1 + 8, k::NUM1 + 8, false),
        btn(pad(0, 3), "0", k::NUM0, k::NUM0, false),
        btn(pad(1, 3), ". (EXIT)", k::DOT, k::DOT, false),
        btn(pad(2, 3), "ENT", k::ENT, k::ENT, false),
        btn((741, 29, 48, 21), "REW (MEASURE -)", k::REW, k::REW, false),
        btn((801, 29, 48, 21), "FF (MEASURE +)", k::FF, k::FF, false),
        btn((741, 63, 48, 21), "STOP (START/STOP)", k::STOP, k::STOP, false),
        btn((801, 63, 48, 21), "PLAY", k::PLAY, k::PLAY, false),
        btn((741, 96, 48, 21), "REC", k::REC, k::REC, false),
    ]
};

/// 단추 판을 받는 곳: GS 롬 음원(`Msx::midi_buttons`)인가 MT-32(`Msx::midi_mt32_buttons`)인가
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BtnTarget {
    /// GS 롬 음원 (SC-55·SC-88 계열·SC-8820·SC-8850)
    Gs,
    /// MT-32 (Munt 단추 흉내)
    Mt32,
}

/// 음원 종류 → 단추 판을 받는 곳
pub fn btn_target(s: DevSound) -> BtnTarget {
    if s == DevSound::Mt32 { BtnTarget::Mt32 } else { BtnTarget::Gs }
}

/// 그림에 단추가 있고 코어가 단추 입력을 받는 음원의 단추 표 (없으면 빈 표 — 눌러도 아무 일 없음)
pub fn buttons_of(s: DevSound) -> &'static [Btn] {
    match s {
        DevSound::Sc55 | DevSound::Sc55Mk1 => &SC55_BTNS,
        DevSound::Sc88 => &SC88_BTNS,
        DevSound::Sc88Pro => &PRO_BTNS,
        DevSound::Sk88Pro => &SK_BTNS,
        DevSound::Sc880 => &SC880_BTNS,
        DevSound::Sc8850 => &SC8850_BTNS,
        DevSound::Sc8820 => &SC8820_BTNS,
        DevSound::Mt32 => &MT32_BTNS,
        DevSound::Jv1080 => &JV_BTNS,
        DevSound::Xv3080 => &XV_BTNS,
        DevSound::Mv30 => &MV_BTNS,
        _ => &[],
    }
}

/// 전면판 그림의 음량(GAIN·VOLUME) 손잡이: 가운데 `(x, y)`·반지름 `r` (그림 좌표), `lab_y` = 그림의 "GAIN" 글 줄(그 아래 14 점에 dB 값, 0 이면 dB 글 없음), `col` = dB 글 색.
/// 돌리면 MIDI 믹서와 같은 기기 음량(`MidiDev.vol`, 0~100)이 바뀐다 — 소리를 만든 뒤 곱하는 값이라 음원 합성은 그대로다 (2026-12-12)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Knob {
    pub x: u16,
    pub y: u16,
    pub r: u16,
    pub lab_y: u16,
    pub col: u32,
}

const fn knob(x: u16, y: u16, r: u16, lab_y: u16, col: u32) -> Option<Knob> {
    Some(Knob { x, y, r, lab_y, col })
}

/// 그림마다 손잡이 자리 (그림 만든 `mkpanels.py` 의 `knob`·`gain_label` 값). 그림이 없는 음원은 `None`
pub fn knob_of(s: DevSound) -> Option<Knob> {
    const OR: u32 = 0x00FF_9A1E;
    match s {
        DevSound::Mt32 => knob(836, 78, 25, 112, OR), // 그림의 "+0.0 dB" 는 y 126
        DevSound::Cm64 => knob(748, 66, 24, 114, 0x00A8_641A),
        DevSound::Sc55 | DevSound::Sc55St => knob(840, 76, 24, 128, OR),
        DevSound::Sc55Mk1 => knob(840, 76, 24, 128, 0x00C4_500A),
        DevSound::Cm32l => knob(470, 90, 30, 22, 0x00A8_641A), // 그림의 "+0.0 dB" 는 손잡이 위 y 36
        DevSound::Fm => knob(760, 78, 28, 126, 0x00FF_B347),
        DevSound::Sf2 => knob(760, 78, 28, 126, 0x0058_C8FF),
        DevSound::UsbOut => knob(760, 78, 28, 126, 0x009A_D04A), // USB: 음량 = Note On 세기 비율
        DevSound::MidRec => knob(760, 78, 28, 126, 0x00FF_5A4A),
        DevSound::Sc88 | DevSound::Sc88Pro | DevSound::Sc880 => knob(176, 48, 17, 82, OR),
        DevSound::Sk88Pro => knob(176, 58, 15, 88, OR), // 2026-12-12: PREVIEW 를 빼고 가운데로
        DevSound::Sc8820 => knob(740, 66, 24, 98, 0x33_3333), // 그림의 "+0.0 dB" 는 y 112 (GAIN 글은 손잡이 위라 lab_y 는 dB 자리 −14)
        DevSound::Sc8850 => knob(176, 46, 17, 80, 0x0022_2222),
        DevSound::VeGsPro => knob(176, 50, 17, 84, 0x0035_D0FF),
        DevSound::Xpgs => knob(176, 50, 17, 84, 0x007D_FF6A),
        DevSound::ScB55 => knob(176, 50, 17, 84, 0x00FF_B020),
        DevSound::Scc1a => knob(176, 50, 17, 84, 0x00FF_6AD0),
        DevSound::Sc155 => knob(856, 66, 20, 108, 0x00C4_500A),
        DevSound::Jv1080 => knob(610, 52, 17, 0, 0x0040_E0C8), // VOLUME (그림에 dB 글 자리가 없어 아래 안내 줄에만)
        DevSound::Xv3080 => knob(610, 52, 17, 0, 0x0058_A8FF), // VOLUME (JV 그림과 같은 자리 — CUTOFF·RESO·EFFECT 는 그림뿐)
        DevSound::Mv30 => knob(847, 117, 17, 0, 0x0058_E0C0), // DATA 다이얼을 기기 음량(GAIN)으로 (실물 MV-30 에는 음량 손잡이가 없어 이 다이얼 하나뿐)
        DevSound::None => None,
    }
}

/// 음량 손잡이 밖의 손잡이 (JV-1080 CUTOFF·RESO — 실물에는 없는 손잡이라 16 채널 모두에 CC74·CC71 을 보낸다, `jv1080::synth::cc_bits`).
/// 차례가 곧 값 칸 번호 (0 = CUTOFF, 1 = RESO). 이름은 아래 안내 줄용
pub fn cc_knobs(s: DevSound) -> &'static [(Knob, &'static str)] {
    const JV: [(Knob, &str); 2] = [
        (Knob { x: 662, y: 52, r: 17, lab_y: 0, col: 0 }, "CUTOFF"),
        (Knob { x: 714, y: 52, r: 17, lab_y: 0, col: 0 }, "RESO"),
    ];
    match s {
        DevSound::Jv1080 => &JV,
        _ => &[],
    }
}

/// CUTOFF·RESO 손잡이 한 번 돌리기 (`[` `]`, 0~127)
pub const CC_STEP: u8 = 4;
/// CUTOFF·RESO 처음 값 (`\`)
pub const CC_HOME: u8 = msx_core::jv1080::synth::CC_CENTER;

/// 손잡이 한 번 돌리기 (MIDI 믹서의 ↑↓ 와 같은 5)
pub const KNOB_STEP: u8 = 5;

/// 음량 0~100 → 손잡이 바늘 방향 (sin, cos) × 1024: 0 = 왼쪽 아래 −135°, 100 = 오른쪽 아래 +135° (표는 파이썬으로 만듦)
#[rustfmt::skip]
const KNOB_DIR: [(i16, i16); 101] = [
    (-724, -724), (-757, -689), (-789, -653), (-819, -615), (-847, -576), (-873, -535),
    (-897, -493), (-920, -450), (-940, -407), (-958, -362), (-974, -316), (-988, -270),
    (-999, -223), (-1009, -176), (-1016, -128), (-1021, -80), (-1023, -32), (-1024, 16),
    (-1022, 64), (-1018, 112), (-1011, 160), (-1003, 208), (-992, 255), (-979, 301),
    (-963, 347), (-946, 392), (-927, 436), (-905, 479), (-881, 521), (-856, 562),
    (-828, 602), (-799, 640), (-768, 677), (-735, 713), (-701, 746), (-665, 779),
    (-628, 809), (-589, 838), (-549, 865), (-507, 889), (-465, 912), (-421, 933),
    (-377, 952), (-332, 969), (-286, 983), (-239, 996), (-192, 1006), (-144, 1014),
    (-96, 1019), (-48, 1023), (0, 1024), (48, 1023), (96, 1019), (144, 1014),
    (192, 1006), (239, 996), (286, 983), (332, 969), (377, 952), (421, 933),
    (465, 912), (507, 889), (549, 865), (589, 838), (628, 809), (665, 779),
    (701, 746), (735, 713), (768, 677), (799, 640), (828, 602), (856, 562),
    (881, 521), (905, 479), (927, 436), (946, 392), (963, 347), (979, 301),
    (992, 255), (1003, 208), (1011, 160), (1018, 112), (1022, 64), (1024, 16),
    (1023, -32), (1021, -80), (1016, -128), (1009, -176), (999, -223), (988, -270),
    (974, -316), (958, -362), (940, -407), (920, -450), (897, -493), (873, -535),
    (847, -576), (819, -615), (789, -653), (757, -689), (724, -724),
];

/// 음량 0~100 → 소리 크기 dB × 10 (20·log10(음량/100), 반올림). 0 은 소리 없음
#[rustfmt::skip]
const KNOB_DB10: [i16; 101] = [
    i16::MIN, -400, -340, -305, -280, -260, -244, -231, -219, -209, -200, -192,
    -184, -177, -171, -165, -159, -154, -149, -144, -140, -136, -132, -128,
    -124, -120, -117, -114, -111, -108, -105, -102, -99, -96, -94, -91,
    -89, -86, -84, -82, -80, -77, -75, -73, -71, -69, -67, -66,
    -64, -62, -60, -58, -57, -55, -54, -52, -50, -49, -47, -46,
    -44, -43, -42, -40, -39, -37, -36, -35, -33, -32, -31, -30,
    -29, -27, -26, -25, -24, -23, -22, -20, -19, -18, -17, -16,
    -15, -14, -13, -12, -11, -10, -9, -8, -7, -6, -5, -4,
    -4, -3, -2, -1, 0,
];

/// 음량 → "+0.0 dB" 꼴 글 (0 = "-inf dB")
pub fn gain_text(vol: u8, buf: &mut [u8; 12]) -> &str {
    let d = KNOB_DB10[usize::from(vol.min(100))];
    if d == i16::MIN {
        return "-inf dB";
    }
    let a = d.unsigned_abs();
    let mut n = 0;
    buf[n] = if d < 0 { b'-' } else { b'+' };
    n += 1;
    if a >= 100 {
        buf[n] = b'0' + (a / 100 % 10) as u8;
        n += 1;
    }
    for ch in [b'0' + (a / 10 % 10) as u8, b'.', b'0' + (a % 10) as u8, b' ', b'd', b'B'] {
        buf[n] = ch;
        n += 1;
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// 정수 제곱근 (내림)
fn isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut x = v;
    let mut y = (x + 1) / 2;
    while y < x {
        x = y;
        y = (x + v / x) / 2;
    }
    x
}

/// 키로 한 번 누를 때 눌러 두는 프레임 수 (60 Hz 에서 약 0.1 초 — 펌웨어가 단추를 읽어 가기에 충분한 시간)
pub const TAP_FRAMES: u8 = 6;

/// 그림 속 견본 값을 지울 자리 (그림 좌표): LCD 안쪽·VOICES 창 안쪽
struct Spots {
    /// 화면이 없는 카드·모양이 다른 그림은 `None` (VOICES 만 고친다)
    lcd: Option<(u32, u32, u32, u32)>,
    lcd_bg: u32,
    voices: (u32, u32, u32, u32),
    /// 막대 그래프를 따로 그린 그림(CM-64)의 자리
    meter: Option<(u32, u32, u32, u32, u32)>,
}

fn spots(s: DevSound) -> Option<Spots> {
    // LCD 칸은 그림에서 주황 바탕(0xE2600A)의 안쪽을 잰 값. VOICES 창은 모든 그림이 같은 자리
    const ORANGE: u32 = 0x00E2_600A;
    const V: (u32, u32, u32, u32) = (22, 31, 108, 59);
    Some(match s {
        DevSound::Sc55 | DevSound::Sc55Mk1 | DevSound::Sc155 | DevSound::Sc55St => Spots { lcd: Some((158, 70, 304, 90)), lcd_bg: ORANGE, voices: (22, 33, 108, 59), meter: None },
        DevSound::Sc88 | DevSound::Sc88Pro | DevSound::Sc880 => Spots { lcd: Some((224, 28, 324, 114)), lcd_bg: ORANGE, voices: V, meter: None },
        DevSound::Sk88Pro => Spots { lcd: Some((224, 22, 324, 110)), lcd_bg: ORANGE, voices: V, meter: None },
        DevSound::Sc8850 => Spots { lcd: Some((224, 20, 324, 130)), lcd_bg: ORANGE, voices: (20, 31, 110, 59), meter: None },
        // 화면이 없는 카드와 모양이 다른 SC-8820 그림: VOICES 수만 읽어 그린다
        DevSound::Sc8820 | DevSound::VeGsPro | DevSound::Xpgs | DevSound::ScB55 | DevSound::Scc1a | DevSound::Cm32l => {
            Spots { lcd: None, lcd_bg: 0, voices: V, meter: None }
        }
        // JV-1080: 그림의 견본 LCD(글·막대)를 통째로 덮고 펌웨어가 쓴 두 줄 × 40 글자를 그린다. VOICES 창은 그림에 없음
        DevSound::Jv1080 => Spots { lcd: Some((191, 27, 358, 112)), lcd_bg: JV_LCD_BG, voices: (0, 0, 0, 0), meter: None },
        // XV-3080: JV-1080 과 같은 자리·같은 글자 LCD (바탕만 파랑)
        DevSound::Xv3080 => Spots { lcd: Some((191, 27, 358, 112)), lcd_bg: XV_LCD.0, voices: (0, 0, 0, 0), meter: None },
        // MV-30: 그림의 견본 LCD 를 덮고 진짜 240×64 점 화면을 늘려 그린다
        DevSound::Mv30 => Spots { lcd: Some((187, 27, 361, 111)), lcd_bg: MV_LCD.0, voices: (0, 0, 0, 0), meter: None },
        DevSound::Mt32 => Spots { lcd: Some((190, 56, 230, 36)), lcd_bg: 0x007F_AE22, voices: (22, 33, 108, 59), meter: None },
        DevSound::Cm64 => Spots { lcd: Some((190, 50, 300, 58)), lcd_bg: 0x007F_AE22, voices: V, meter: Some((506, 52, 182, 56, 0x0017_181B)) },
        // GM (우리 음원, 그림 `gm_body`): 윗줄 이름 칸 + 아래 채널 16 막대 칸
        DevSound::Fm => Spots { lcd: Some((158, 70, 394, 24)), lcd_bg: 0x002A_1A08, voices: (22, 33, 108, 59), meter: Some((160, 96, 390, 62, 0x002A_1A08)) },
        DevSound::Sf2 => Spots { lcd: Some((158, 70, 394, 24)), lcd_bg: 0x000E_2230, voices: (22, 33, 108, 59), meter: Some((160, 96, 390, 62, 0x000E_2230)) },
        // 음원 없는 기계 (그림 `io_body`): VOICES 대신 왼쪽 상태 창(폭 0 = 숫자 안 그림)
        DevSound::UsbOut => Spots { lcd: Some((158, 70, 394, 24)), lcd_bg: 0x0014_2008, voices: (0, 0, 0, 0), meter: Some((160, 96, 390, 62, 0x0014_2008)) },
        DevSound::MidRec => Spots { lcd: Some((158, 70, 394, 24)), lcd_bg: 0x0024_0C0C, voices: (0, 0, 0, 0), meter: Some((160, 96, 390, 62, 0x0024_0C0C)) },
        _ => return None,
    })
}

/// JV-1080 그림의 LCD 바탕색 (PNG 에서 잰 값)과 글자 색
const JV_LCD_BG: u32 = 0x007B_BEB2;
const JV_LCD_INK: u32 = 0x0012_2A26;
/// 빈 글자 칸 (점 칸 모양으로 살짝 어둡게)
const JV_LCD_CELL: u32 = 0x0072_B2A6;
/// XV-3080 그림의 LCD (바탕, 글자, 빈 칸) — 바탕은 PNG 에서 잰 값
const XV_LCD: (u32, u32, u32) = (0x009A_BEF7, 0x0010_1E44, 0x008E_B2EE);
/// MV-30 그림의 LCD (바탕, 켜진 점) — 바탕은 PNG 에서 잰 값
const MV_LCD: (u32, u32) = (0x00B1_CC9E, 0x0018_2410);

/// 그림의 MIDI 표시등 가운데 (`mkpanels.py` 의 `led` 자리) — 코어가 표시등 값을 주는 기종만
fn midi_led(s: DevSound) -> Option<(u32, u32)> {
    match s {
        DevSound::Mt32 => Some((441, 69)),
        DevSound::Cm64 => Some((810, 40)),
        DevSound::Cm32l => Some((690, 175)),
        DevSound::Fm | DevSound::Sf2 | DevSound::UsbOut | DevSound::MidRec => Some((600, 78)),
        _ => None,
    }
}

/// 창 상태: 꽂힌 음원 목록·고른 탭·그림·코어 값
pub struct FrontWin<'a> {
    kinds: [DevSound; MAX],
    n: usize,
    sel: usize,
    /// 풀어 둔 RGBA 그림들 (탭마다 `(시작, 폭, 높이)`)
    buf: &'a mut [u8],
    pic: [Option<(usize, u32, u32)>; MAX],
    live: [Live; MAX],
    /// `set_live` 부른 횟수 (읽는 주기를 줄이려고)
    tick: u8,
    /// 단추 입력 (F3): 키로 한 번 누른 단추 판과 남은 프레임 수, 마우스로 누르고 있는 단추 판, 마지막으로 내보낸 판, 키보드로 고른 단추 번호
    tap: u32,
    tap_left: u8,
    mouse_bits: u32,
    mouse_down: bool,
    sent: u32,
    cursor: usize,
    /// 잠금(같이 누르기): `\` 로 켜고 끈다. 켜져 있으면 `[`·`]`·Space·마우스가 단추를 잠깐 누르는 대신 눌린 채로 잠그거나 푼다 — 여러 단추를 함께 누를 수 있다 (2026-12-12)
    hold: bool,
    latch: u32,
    /// 탭마다 기계 틀 칸 번호 (음량을 돌려줄 때), 탭마다 지금 음량 (부르는 쪽이 `set_vols` 로 넣음), 돌린 결과 (칸, 새 음량)
    slot: [usize; MAX],
    vol: [u8; MAX],
    gain_out: Option<(usize, u8)>,
    /// 마지막으로 그린 자리 (마우스 좌표를 그림 좌표로 바꾸려고)
    geo: Geo,
    /// 고른 탭 그림을 화면 크기로 늘려 둔 화소 (부르는 쪽이 [`FrontWin::set_cache`] 로 빌려 줌). 다시 그릴 때마다 늘리면 한 번에 수십 ms 라
    /// 늘리기는 탭·배율이 바뀔 때만 하고, 그릴 때는 줄째 복사만 한다 (2026-12-12 실기 로그: 전면창이 떠 있으면 MSX 가 느려짐)
    scaled: &'a mut [u32],
    /// `scaled` 에 든(또는 만드는 중인) 그림의 열쇠와 다 만든 줄 수. 늘리기는 [`FrontWin::prep`] 이 프레임마다 몇 줄씩 —
    /// 창을 여는 프레임에 72만 점을 한꺼번에 늘리면 MSX 가 수십 ms 멈춘다 (2026-12-12 실기 로그 62~89 ms). 다 만든 줄부터 보인다
    scaled_key: Option<ScaleKey>,
    scaled_rows: u32,
    /// 파일 연주 (마스터님 2026-12-12): Ins·FILE 단추 = 고르기 창을 열어 달라, Del·멈춤 단추 = 멈춰 달라 (부르는 쪽이 [`FrontWin::file_step`] 으로 가져감)
    file_out: bool,
    stop_out: bool,
    /// PgUp(-1)·PgDn(+1) = 연주 목록의 이전·다음 곡 (부르는 쪽이 가져감)
    skip_out: i8,
    /// 연주 중인 곡: (기계 틀 칸, 파일 이름 글자, 그 길이, 지난 초) — 부르는 쪽이 [`FrontWin::set_play`] 로 넣음
    play: Option<(usize, [u8; 64], usize, u32)>,
    /// CUTOFF·RESO 손잡이 값 ([`cc_knobs`], JV-1080). GS 롬 음원 자리는 하나뿐이라 한 벌
    cc: [u8; 2],
    /// 음원 고르기 상자: 열려 있으면 커서 칸, 못 고르는 칸(롬 없음) 비트, 열어 달라(부르는 쪽이 롬 유무를 알아 와 [`FrontWin::open_pick`]),
    /// 고른 것, 마지막으로 그린 자리 (첫 칸 x·y, 줄기 폭, 줄 높이)
    pick: Option<usize>,
    pick_dim: u32,
    pick_ask: bool,
    pick_out: Option<PickSyn>,
    pick_geo: (u32, u32, u32, u32),
}

/// 늘린 그림의 열쇠: (그림 시작, 폭, 높이, 배율, 화소 순서 BGR) — 같으면 늘린 그림을 다시 쓴다 (창을 닫았다 열어도, 부르는 쪽이 간직)
pub type ScaleKey = (usize, u32, u32, u32, bool);

/// 마지막으로 그린 자리: 전면판 왼쪽 위·배율과 탭 칸들 (화면 좌표)
#[derive(Clone, Copy, Default)]
struct Geo {
    ok: bool,
    px: u32,
    py: u32,
    sc: u32,
    tab_y: u32,
    tab_h: u32,
    tabs: [(u32, u32); MAX],
    /// 탭 줄 오른쪽 FILE·멈춤 단추 (x, 폭)
    file: (u32, u32),
}

impl<'a> FrontWin<'a> {
    /// 그림 없이 연다 (이전에 고른 탭 번호는 `keep`)
    pub fn new(sound: [DevSound; MAX], keep: usize) -> FrontWin<'static> {
        FrontWin::with_pics(sound, keep, &mut [], [None; MAX])
    }

    /// 풀어 둔 그림과 함께 연다
    pub fn with_pics(
        sound: [DevSound; MAX],
        keep: usize,
        buf: &'a mut [u8],
        pic: [Option<(usize, u32, u32)>; MAX],
    ) -> Self {
        let (kinds, n) = plugged(sound);
        let mut slot = [0usize; MAX];
        let mut k = 0;
        for (i, s) in sound.iter().enumerate() {
            if *s != DevSound::None && k < MAX {
                slot[k] = i;
                k += 1;
            }
        }
        FrontWin {
            kinds,
            n,
            sel: keep.min(n.saturating_sub(1)),
            buf,
            pic,
            live: [Live::NONE; MAX],
            tick: 0,
            tap: 0,
            tap_left: 0,
            mouse_bits: 0,
            mouse_down: false,
            sent: 0,
            cursor: 0,
            hold: false,
            latch: 0,
            slot,
            vol: [100; MAX],
            gain_out: None,
            geo: Geo::default(),
            scaled: &mut [],
            scaled_key: None,
            scaled_rows: 0,
            file_out: false,
            stop_out: false,
            skip_out: 0,
            play: None,
            cc: [CC_HOME; 2],
            pick: None,
            pick_dim: 0,
            pick_ask: false,
            pick_out: None,
            pick_geo: (0, 0, 0, 0),
        }
        .homed()
    }

    fn homed(mut self) -> Self {
        self.cursor = self.home_cursor();
        self
    }

    /// 커서를 음량 다이얼(GAIN)로 — 창을 열 때마다 (다이얼이 없는 탭은 첫 단추). 마스터님 2026-12-13
    pub fn home(&mut self) {
        self.cursor = self.home_cursor();
    }

    /// 음원 고르기 상자를 열어 달라 (기기가 하나도 없이 창을 열었을 때 부르는 쪽이)
    pub fn ask_pick(&mut self) {
        self.pick_ask = true;
    }

    /// 고르기 상자를 열어 달라는 청이 있었나 (가져가면 지워짐) — 부르는 쪽이 롬 유무를 알아 와 [`FrontWin::open_pick`] 을 부른다
    pub fn pick_ask_step(&mut self) -> bool {
        core::mem::take(&mut self.pick_ask)
    }

    /// 고르기 상자를 연다. `dim` = 못 고르는 칸(롬 없음)의 비트. 커서는 지금 탭의 음원 칸부터
    pub fn open_pick(&mut self, dim: u32) {
        let unplug = PICK.iter().position(|p| *p == Some(PickSyn::Unplug)).unwrap_or(0);
        self.pick_dim = dim | if self.n == 0 { 1 << unplug } else { 0 };
        let cur = self.cur_kind();
        let at = PICK.iter().position(|p| p.is_some_and(|p| pick_is(p, cur)));
        let free = (0..PICK_CELLS).find(|&i| PICK[i].is_some() && self.pick_dim >> i & 1 == 0);
        self.pick = Some(at.or(free).unwrap_or(0));
    }

    /// 고르기 상자가 열려 있나
    pub fn pick_open(&self) -> bool {
        self.pick.is_some()
    }

    /// 고르기 상자에서 고른 것 (가져가면 지워짐). 상자는 부르는 쪽이 꽂는 데 성공하면 창을 새로 만들며 닫힌다
    pub fn pick_step(&mut self) -> Option<PickSyn> {
        self.pick_out.take()
    }

    /// 탭이 하나도 없나
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// 고르기 상자의 키. 창을 닫아야 하면 `true` (기기가 없는데 Esc)
    fn pick_key(&mut self, at: usize, k: Key) -> bool {
        let step = |from: usize, d: isize| {
            // 빈 칸은 건너뛴다 (같은 방향으로 계속)
            let mut i = from as isize;
            for _ in 0..PICK_CELLS {
                i = (i + d).rem_euclid(PICK_CELLS as isize);
                if PICK[i as usize].is_some() {
                    return i as usize;
                }
            }
            from
        };
        match k {
            Key::Esc => {
                self.pick = None;
                return self.n == 0;
            }
            Key::Up => self.pick = Some(step(at, -1)),
            Key::Down => self.pick = Some(step(at, 1)),
            Key::Left => self.pick = Some(step(at, -(PICK_ROWS as isize))),
            Key::Right => self.pick = Some(step(at, PICK_ROWS as isize)),
            Key::Enter | Key::Space if self.pick_dim >> at & 1 == 0 => self.pick_out = PICK[at],
            _ => {}
        }
        false
    }

    /// 고르기 상자를 그린다 (전면판 자리 위에) — 아래 키 안내 줄도 상자의 키로 바꾼다
    fn draw_pick(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32, (x, y, w): (u32, u32, u32), at: usize) {
        const EDGE: u32 = 0x00FF_B030;
        let py = y + TAB_H * sc;
        let (bx, by) = (x + 8 * sc, py + 3 * sc);
        let (bw, bh) = ((w - 16 * sc).min(600 * sc), (PANEL_H - 6) * sc);
        c.fill_rect(bx, by, bw, bh, 0x0016_1A2E);
        c.frame(bx, by, bw, bh, EDGE);
        c.frame(bx + sc, by + sc, bw - 2 * sc, bh - 2 * sc, EDGE);
        let mut tb = [0u8; 20];
        let seat = text20(format_args!("{}", if self.n == 0 { 1 } else { self.sel + 1 }));
        tb.copy_from_slice(&seat);
        let tx = bx + 12 * sc;
        let tx = tx + c.text_s(f, tx, by + 7 * sc, crate::browse_ui::pick("음원 고르기 - ", "Pick a sound module - slot ", "音源を選ぶ - "), EDGE, None, sc);
        let tx = tx + c.text_s(f, tx, by + 7 * sc, core::str::from_utf8(&tb).unwrap_or("").trim_end(), EDGE, None, sc);
        c.text_s(f, tx, by + 7 * sc, crate::browse_ui::pick("번 자리", "", "番"), EDGE, None, sc);
        let (cw, rh) = ((bw - 16 * sc) / 3, 19 * sc);
        let (gx, gy) = (bx + 8 * sc, by + 32 * sc);
        self.pick_geo = (gx, gy, cw, rh);
        let cur = self.cur_kind();
        let none = crate::browse_ui::pick("롬 없음", "no ROM", "ROMなし");
        for (i, p) in PICK.iter().enumerate() {
            let Some(p) = *p else { continue };
            let (cx, cy) = (gx + (i / PICK_ROWS) as u32 * cw, gy + (i % PICK_ROWS) as u32 * rh);
            let (sel, dim) = (i == at, self.pick_dim >> i & 1 != 0);
            if sel {
                c.fill_rect(cx, cy, cw - 8 * sc, rh - sc, if dim { 0x0050_4630 } else { EDGE });
            }
            let col = match (sel, dim) {
                (true, false) => 0x0014_141E,
                (_, true) => 0x006E_7282,
                _ => 0x00E8_ECF8,
            };
            if self.n > 0 && pick_is(p, cur) {
                c.fill_rect(cx + 5 * sc, cy + 6 * sc, 6 * sc, 6 * sc, if sel { 0x0010_6030 } else { 0x005A_DC8C });
            }
            let nw = c.text_s(f, cx + 16 * sc, cy + sc, pick_name(p), col, None, sc);
            if dim && p != PickSyn::Unplug {
                c.text_s(f, (cx + cw - 12 * sc).saturating_sub(f.text_width(none) * sc).max(cx + 22 * sc + nw), cy + sc, none, 0x006E_7282, None, sc);
            }
        }
        // 키 안내 줄
        let hy = y + (TAB_H + PANEL_H) * sc;
        c.fill_rect(x + sc, hy, w - 2 * sc, HINT_H * sc - sc, 0x0018_181C);
        let hint = crate::browse_ui::pick(
            "Enter 이 음원으로 · Esc 그대로 두기",
            "Enter use this module · Esc keep",
            "Enter この音源にする · Esc そのまま",
        );
        let hw = c.text_s(f, x + 8 * sc, hy + 4 * sc, hint, 0x00C8_C8D0, None, sc);
        if self.n > 0 {
            let dx = x + 8 * sc + hw + 20 * sc;
            c.fill_rect(dx, hy + 9 * sc, 6 * sc, 6 * sc, 0x005A_DC8C);
            c.text_s(f, dx + 10 * sc, hy + 4 * sc, crate::browse_ui::pick("지금 음원", "current", "今の音源"), 0x0096_96A0, None, sc);
        }
    }

    /// CUTOFF·RESO 손잡이 값을 넣는다 (창을 열 때 — 부르는 쪽이 지난 값을 간직)
    pub fn set_cc(&mut self, v: [u8; 2]) {
        self.cc = [v[0].min(127), v[1].min(127)];
    }

    /// CUTOFF·RESO 손잡이 값 (닫을 때 부르는 쪽이 간직)
    pub fn cc(&self) -> [u8; 2] {
        self.cc
    }

    /// 고른 탭의 기계 틀 칸 번호 (꽂힌 음원이 없으면 `None`)
    pub fn cur_dev(&self) -> Option<usize> {
        (self.n > 0).then(|| self.slot[self.sel.min(self.n - 1)])
    }

    /// 파일 연주 요청을 가져간다: (고르기 창을 열어 달라, 연주를 멈춰 달라)
    pub fn file_step(&mut self) -> (bool, bool) {
        (core::mem::take(&mut self.file_out), core::mem::take(&mut self.stop_out))
    }

    /// 이전·다음 곡 요청을 가져간다 (-1 = 이전, +1 = 다음, 0 = 없음)
    pub fn skip_step(&mut self) -> i8 {
        core::mem::take(&mut self.skip_out)
    }

    /// 연주 중인 곡을 알린다 `(기계 틀 칸, 파일 이름, 지난 초)` — 그 기기의 탭에서 이름·시간과 멈춤 단추가 보인다. 바뀌었으면 `true`
    pub fn set_play(&mut self, p: Option<(usize, &str, u32)>) -> bool {
        let new = p.map(|(d, name, secs)| {
            let mut b = [0u8; 64];
            let mut n = name.len().min(b.len());
            while !name.is_char_boundary(n) {
                n -= 1;
            }
            b[..n].copy_from_slice(&name.as_bytes()[..n]);
            (d, b, n, secs)
        });
        let changed = new.map(|p| (p.0, p.2, p.3, p.1)) != self.play.map(|p| (p.0, p.2, p.3, p.1));
        self.play = new;
        changed
    }

    /// 고른 탭의 기기가 곡을 연주 중인가
    fn playing_here(&self) -> bool {
        self.play.is_some_and(|p| self.cur_dev() == Some(p.0))
    }

    /// 늘린 그림을 둘 자리를 빌려 준다 (없으면 그릴 때마다 점째 늘려 그림 — 느림). 닫을 때 [`FrontWin::into_bufs`] 로 돌려받는다
    /// `done` = 이 자리에 이미 다 늘려 둔 그림의 열쇠 (지난번 창이 [`FrontWin::into_bufs`] 로 돌려준 것, 그림이 그대로일 때만) — 같은 탭이면 다시 늘리지 않는다
    pub fn set_cache(&mut self, scaled: &'a mut [u32], done: Option<ScaleKey>) {
        self.scaled = scaled;
        self.scaled_key = done;
        self.scaled_rows = done.map_or(0, |k| PANEL_H * k.3);
    }

    /// 늘린 그림을 `rows` 줄 더 만든다 (부르는 쪽이 프레임마다 — 한 프레임 일을 작게). 새 줄을 만들었으면 `true` (다시 그리면 그 줄이 보임)
    pub fn prep(&mut self, rows: u32) -> bool {
        let Some((off, pw, ph, sc, bgr)) = self.scaled_key else { return false };
        let (dw, dh) = (PANEL_W * sc, PANEL_H * sc);
        let len = (pw * ph * 4) as usize;
        if self.scaled_rows >= dh || self.scaled.len() < (dw * dh) as usize || self.buf.len() < off + len {
            return false;
        }
        let src = &self.buf[off..off + len];
        let to = (self.scaled_rows + rows.max(1)).min(dh);
        for oy in self.scaled_rows..to {
            let row = &mut self.scaled[(oy * dw) as usize..((oy + 1) * dw) as usize];
            for (ox, d) in (0..dw).zip(row.iter_mut()) {
                let v = crate::status::rgba_scaled_px(src, (pw, ph), (dw, dh), (ox, oy), false, [0; 3], PANEL_BG, 0);
                *d = if bgr { v } else { (v & 0xFF) << 16 | (v & 0xFF00) | (v >> 16 & 0xFF) }; // `Canvas::px` 와 같은 바꿈
            }
        }
        self.scaled_rows = to;
        true
    }

    /// 그림 자리와 늘린 그림 자리를 돌려준다
    /// 돌려줌의 셋째 = 다 늘려 둔 그림의 열쇠 (만들다 말았으면 `None`) — 다음에 열 때 [`FrontWin::set_cache`] 에 넘긴다
    pub fn into_bufs(self) -> (&'a mut [u8], &'a mut [u32], Option<ScaleKey>) {
        let done = self.scaled_key.filter(|k| self.scaled_rows >= PANEL_H * k.3);
        (self.buf, self.scaled, done)
    }

    /// 쓰던 그림 자리를 돌려준다 (부르는 쪽이 다시 쓰도록)
    pub fn into_buf(self) -> &'a mut [u8] {
        self.buf
    }

    /// 탭마다 음원 종류
    pub fn kinds(&self) -> &[DevSound] {
        &self.kinds[..self.n]
    }

    /// 고른 탭 번호 (다시 열 때 이어받으려고 부르는 쪽이 기억)
    pub fn sel(&self) -> usize {
        self.sel
    }

    /// 고른 탭의 음원 종류
    pub fn cur_kind(&self) -> DevSound {
        self.kinds[self.sel]
    }

    /// 꽂힌 음원 수
    pub fn count(&self) -> usize {
        self.n
    }

    /// 코어가 내준 값을 넣는다. 바뀐 것이 있으면 `true` (그때만 다시 그리면 됨)
    /// `get(기계 칸 번호, 음원 종류)` 로 탭마다 값을 읽는다
    pub fn set_live(&mut self, get: impl Fn(usize, DevSound) -> Live) -> bool {
        // 읽는 주기를 줄인다: 첫 번째 부름은 읽고, 그 뒤로 `LIVE_EVERY` 번에 한 번만 읽는다
        let due = self.tick == 0;
        self.tick = if self.tick + 1 >= LIVE_EVERY { 0 } else { self.tick + 1 };
        if !due {
            return false;
        }
        let mut changed = false;
        for i in 0..self.n {
            let mut v = get(self.slot[i], self.kinds[i]); // 첫 값 = 기계 칸 번호 (빈 칸을 당긴 탭 번호가 아님)
            // 화면을 다시 쓰는 도중이라 글자를 못 읽은 순간은 직전 글자를 그대로 둔다 (깜박임 방지)
            if v.text.is_none() {
                v.text = self.live[i].text;
            }
            if v != self.live[i] {
                self.live[i] = v;
                changed |= i == self.sel;
            }
        }
        changed
    }

    /// 탭을 바꾼다 (바뀌면 눌러 둔 단추를 모두 떼고 고른 단추를 처음으로)
    fn set_sel(&mut self, s: usize) {
        if s != self.sel {
            self.sel = s;
            self.tap = 0;
            self.tap_left = 0;
            self.mouse_bits = 0;
            self.mouse_down = false;
            self.cursor = self.home_cursor();
            self.hold = false;
            self.latch = 0;
        }
    }

    /// 탭을 열 때의 키보드 칸: 손잡이(음량 다이얼)가 있으면 손잡이 — `[`·`]` 가 바로 음량을 돌린다 (마스터님 2026-12-12). ↑↓ 로 단추로 옮김
    fn home_cursor(&self) -> usize {
        if self.cur_knob().is_some() { self.cur_btns().len() } else { 0 }
    }

    /// 고른 탭의 단추 표
    pub fn cur_btns(&self) -> &'static [Btn] {
        if self.n == 0 { &[] } else { buttons_of(self.kinds[self.sel.min(self.n - 1)]) }
    }

    /// 고른 탭의 손잡이 (그림이 있을 때만 — 그림이 없으면 돌릴 것이 안 보인다)
    pub fn cur_knob(&self) -> Option<Knob> {
        let cur = self.sel.min(self.n.saturating_sub(1));
        if self.n == 0 || self.pic[cur].is_none() { None } else { knob_of(self.kinds[cur]) }
    }

    /// 고른 탭의 CUTOFF·RESO 손잡이 (음량 손잡이가 보일 때만)
    fn cur_cc_knobs(&self) -> &'static [(Knob, &'static str)] {
        if self.cur_knob().is_some() { cc_knobs(self.kinds[self.sel.min(self.n - 1)]) } else { &[] }
    }

    /// 키보드로 고를 수 있는 칸 수 (단추들 + 음량 손잡이 + CUTOFF·RESO)
    fn items(&self) -> usize {
        self.cur_btns().len() + usize::from(self.cur_knob().is_some()) + self.cur_cc_knobs().len()
    }

    /// 키보드로 CUTOFF·RESO 손잡이를 골랐으면 그 값 칸 번호 (음량 손잡이 다음 칸들)
    pub fn on_cc(&self) -> Option<usize> {
        let base = self.cur_btns().len() + 1;
        (self.cur_knob().is_some() && self.cursor >= base).then(|| self.cursor - base).filter(|&i| i < self.cur_cc_knobs().len())
    }

    /// CUTOFF·RESO 를 돌린다 (`up` = 오른쪽)
    fn turn_cc(&mut self, i: usize, up: bool) {
        let v = self.cc[i];
        self.cc[i] = if up { v.saturating_add(CC_STEP).min(127) } else { v.saturating_sub(CC_STEP) };
    }

    /// 키보드로 손잡이를 골랐나 (손잡이는 단추들 다음 칸)
    pub fn on_knob(&self) -> bool {
        self.cur_knob().is_some() && self.cursor == self.cur_btns().len()
    }

    /// 기계 틀 칸마다 음량을 넣는다 (MIDI 믹서 등 다른 곳에서 바뀐 것도 따라가게 — 부르는 쪽이 프레임마다). 고른 탭 값이 바뀌었으면 `true`
    pub fn set_vols(&mut self, vols: [u8; MAX]) -> bool {
        let mut changed = false;
        for i in 0..self.n {
            let v = vols[self.slot[i]].min(100);
            if v != self.vol[i] {
                self.vol[i] = v;
                changed |= i == self.sel;
            }
        }
        changed
    }

    /// 고른 탭의 음량
    pub fn cur_vol(&self) -> u8 {
        self.vol[self.sel.min(MAX - 1)]
    }

    /// 고른 탭의 손잡이를 `KNOB_STEP` 만큼 돌린다 (`up` = 오른쪽)
    fn turn(&mut self, up: bool) {
        let i = self.sel.min(MAX - 1);
        let v = self.vol[i];
        let nv = if up { v.saturating_add(KNOB_STEP).min(100) } else { v.saturating_sub(KNOB_STEP) };
        if nv != v {
            self.vol[i] = nv;
            self.gain_out = Some((self.slot[i], nv));
        }
    }

    /// 손잡이를 돌렸으면 (기계 틀 칸, 새 음량) 을 한 번 돌려준다 — 부르는 쪽이 `MidiDev.vol` 에 넣는다
    pub fn gain_step(&mut self) -> Option<(usize, u8)> {
        self.gain_out.take()
    }

    /// 키보드로 고른 단추 번호 (표 안)
    pub fn cursor(&self) -> usize {
        self.cursor
    }

    /// 지금 눌려 있는 단추 판 (키로 누른 것 + 마우스로 누르는 중인 것 + 잠근 것)
    pub fn held(&self) -> u32 {
        self.tap | self.mouse_bits | self.latch
    }

    /// 잠금(같이 누르기)이 켜져 있나
    pub fn hold_on(&self) -> bool {
        self.hold
    }

    /// 잠가 둔 단추 판
    pub fn latched(&self) -> u32 {
        self.latch
    }

    /// 단추 `bit` 를 키로 누른다: 잠금이 켜져 있으면 잠그거나 풀고, 아니면 잠깐 누른다
    fn press_bit(&mut self, bit: u8) {
        if self.hold {
            self.latch ^= 1 << bit;
        } else {
            self.tap_bit(bit);
        }
    }

    /// 키로 코어 단추 `bit` 를 한 번 누른다 (`TAP_FRAMES` 프레임 동안). 이미 누르는 중이면 새것으로 바꾼다
    fn tap_bit(&mut self, bit: u8) {
        self.tap = 1 << bit;
        self.tap_left = TAP_FRAMES;
    }

    /// 키 하나. 닫아야 하면 `true` (Esc·Enter).
    /// 단추 키(고른 탭에 단추가 있을 때만): ↑↓ 단추 고르기, `[` 왼쪽 반(◀)·`]` 오른쪽 반(▶)·Space 오른쪽 반(한 개짜리는 그 단추) 한 번 누르기
    pub fn key(&mut self, k: Key) -> bool {
        let bs = self.cur_btns();
        let items = self.items();
        let knob = self.on_knob();
        let cc = self.on_cc();
        if let Some(at) = self.pick {
            return self.pick_key(at, k);
        }
        match k {
            Key::Esc | Key::Enter => return true,
            Key::Home => self.pick_ask = true,
            // 파일 연주: Ins = 고르기 창 (연주 중이면 다른 곡), Del = 멈춤
            Key::Insert if self.n > 0 => self.file_out = true,
            Key::Delete if self.n > 0 => self.stop_out = true, // 연주 중 = 멈춤, 멈춰 있으면 = 다시 (부르는 쪽이 정함)
            // PgUp·PgDn = 연주 목록의 이전·다음 곡 (마스터님 2026-12-13)
            Key::PageUp if self.n > 0 => self.skip_out = -1,
            Key::PageDown if self.n > 0 => self.skip_out = 1,
            Key::Tab | Key::Right if self.n > 0 => self.set_sel((self.sel + 1) % self.n),
            Key::Left if self.n > 0 => self.set_sel((self.sel + self.n - 1) % self.n),
            Key::Num(i) if (1..=self.n as u8).contains(&i) => self.set_sel(usize::from(i) - 1),
            Key::Down if items > 0 => self.cursor = (self.cursor + 1) % items,
            Key::Up if items > 0 => self.cursor = (self.cursor + items - 1) % items,
            Key::PanLeft if knob => self.turn(false),
            Key::PanRight | Key::Space if knob => self.turn(true),
            // CUTOFF·RESO: [ ] 로 돌리고 \ 는 처음 값(64)으로 (마스터님 규칙: 조정은 [ ], 처음 값은 \)
            Key::PanLeft if cc.is_some() => self.turn_cc(cc.unwrap_or(0), false),
            Key::PanRight | Key::Space if cc.is_some() => self.turn_cc(cc.unwrap_or(0), true),
            Key::PanCenter if cc.is_some() => self.cc[cc.unwrap_or(0)] = CC_HOME,
            Key::PanLeft if !bs.is_empty() => self.press_bit(bs[self.cursor.min(bs.len() - 1)].l),
            Key::PanRight | Key::Space if !bs.is_empty() => self.press_bit(bs[self.cursor.min(bs.len() - 1)].r),
            // 잠금 켜기·끄기 (끄면 잠근 단추를 모두 뗀다)
            Key::PanCenter if !bs.is_empty() => {
                self.hold = !self.hold;
                if !self.hold {
                    self.latch = 0;
                }
            }
            _ => {}
        }
        false
    }

    /// 창을 새로 만든 직후: 아직 누르고 있는 마우스 단추를 새 누름으로 받지 않는다 (음원을 마우스로 골라 창이 바뀌었을 때 — 떼면 풀림)
    pub fn hold_mouse(&mut self) {
        self.mouse_down = true;
    }

    /// 마우스 한 번 (화면 좌표 `x`·`y`, 왼쪽 단추를 누르고 있나). 그림 위 단추를 누르면 누르고 있는 동안 눌림, 떼면 뗌 — 누른 채 단추 밖으로 나가도 뗄 때까지 눌린 채.
    /// 탭 줄을 누르면 그 탭으로 바꾼다. 다시 그려야 하면 `true`
    pub fn mouse(&mut self, x: i32, y: i32, down: bool) -> bool {
        if !down {
            let was = self.mouse_down || self.mouse_bits != 0;
            self.mouse_down = false;
            self.mouse_bits = 0;
            return was;
        }
        if self.mouse_down || !self.geo.ok {
            return false; // 누른 채 끌기는 새 누름이 아님
        }
        // 고르기 상자가 열려 있으면 칸만 받는다 (누르면 그 음원으로)
        if self.pick.is_some() {
            self.mouse_down = true;
            let (gx, gy, cw, rh) = self.pick_geo;
            let (dx, dy) = (x - gx as i32, y - gy as i32);
            if cw == 0 || rh == 0 || dx < 0 || dy < 0 {
                return false;
            }
            let i = (dx as u32 / cw) as usize * PICK_ROWS + (dy as u32 / rh) as usize;
            if dx as u32 / cw >= 3 || dy as u32 / rh >= PICK_ROWS as u32 || PICK[i].is_none() {
                return false;
            }
            self.pick = Some(i);
            if self.pick_dim >> i & 1 == 0 {
                self.pick_out = PICK[i];
            }
            return true;
        }
        self.mouse_down = true;
        let g = self.geo;
        let (x, y) = (i64::from(x), i64::from(y));
        // 탭 줄 (오른쪽 FILE·멈춤 단추 먼저)
        if y >= i64::from(g.tab_y) && y < i64::from(g.tab_y + g.tab_h) {
            if self.n > 0 && x >= i64::from(g.file.0) && x < i64::from(g.file.0 + g.file.1) {
                if self.playing_here() {
                    self.stop_out = true;
                } else {
                    self.file_out = true;
                }
                return true;
            }
            for (i, &(tx, tw)) in g.tabs.iter().enumerate().take(self.n) {
                if x >= i64::from(tx) && x < i64::from(tx + tw) {
                    self.set_sel(i);
                    self.mouse_down = true;
                    return true;
                }
            }
            return false;
        }
        // 전면판 그림 속 단추
        let sc = i64::from(g.sc.max(1));
        let (qx, qy) = ((x - i64::from(g.px)).div_euclid(sc), (y - i64::from(g.py)).div_euclid(sc));
        let bs = self.cur_btns();
        for (i, b) in bs.iter().enumerate() {
            if let Some(bit) = b.hit(qx as i32, qy as i32) {
                // 잠금이 켜져 있으면 누를 때마다 잠그기·풀기, 아니면 누르는 동안만
                if self.hold {
                    self.latch ^= 1 << bit;
                } else {
                    self.mouse_bits = 1 << bit;
                }
                self.cursor = i;
                return true;
            }
        }
        // 손잡이: 왼쪽 반을 누르면 한 칸 줄이고 오른쪽 반은 한 칸 올린다
        if let Some(kn) = self.cur_knob() {
            let (cx, cy, r) = (i64::from(kn.x), i64::from(kn.y), i64::from(kn.r) + 4);
            if (qx - cx).abs() <= r && (qy - cy).abs() <= r {
                self.cursor = bs.len();
                self.turn(qx >= cx);
                return true;
            }
        }
        for (i, (kn, _)) in self.cur_cc_knobs().iter().enumerate() {
            let (cx, cy, r) = (i64::from(kn.x), i64::from(kn.y), i64::from(kn.r) + 4);
            if (qx - cx).abs() <= r && (qy - cy).abs() <= r {
                self.cursor = bs.len() + 1 + i;
                self.turn_cc(i, qx >= cx);
                return true;
            }
        }
        false
    }

    /// 프레임마다 한 번 부른다: 키로 누른 단추의 남은 시간을 줄이고, 눌린 단추 판이 지난번에 내보낸 것과 달라졌으면 그 판을 돌려준다 (부르는 쪽이 `Msx::midi_buttons` 에 넣음).
    /// 탭이 단추 없는 음원이면 늘 `None`. 창을 닫을 때는 [`Self::release_all`] 을 부른다.
    pub fn buttons_step(&mut self) -> Option<u32> {
        if self.tap_left > 0 {
            self.tap_left -= 1;
            if self.tap_left == 0 {
                self.tap = 0;
            }
        }
        let mut want = if self.cur_btns().is_empty() { 0 } else { self.held() };
        // JV-1080: CUTOFF·RESO 값도 같은 판에 실어 보낸다 (음원이 바뀐 값만 CC 로 — `jv1080::synth::cc_bits`)
        if self.n > 0 && !cc_knobs(self.kinds[self.sel.min(self.n - 1)]).is_empty() {
            want |= msx_core::jv1080::synth::cc_bits(self.cc[0], self.cc[1]);
        }
        (want != core::mem::replace(&mut self.sent, want)).then_some(want)
    }

    /// 눌린 단추를 모두 뗀다 (창을 닫을 때). 내보내야 할 판(떼기, 0)이 있으면 돌려준다
    pub fn release_all(&mut self) -> Option<u32> {
        self.hold = false;
        self.latch = 0;
        self.tap = 0;
        self.tap_left = 0;
        self.mouse_bits = 0;
        self.mouse_down = false;
        (core::mem::replace(&mut self.sent, 0) != 0).then_some(0)
    }

    /// 창 크기 (화면이 좁으면 배율을 1 로 낮춤) → (배율, 폭, 높이)
    fn size(c: &Canvas<'_>, sc: u32) -> (u32, u32, u32) {
        let sc = if PANEL_W * sc > c.w || (PANEL_H + TAB_H + HINT_H) * sc > c.h { 1 } else { sc };
        (sc, PANEL_W * sc, (PANEL_H + TAB_H + HINT_H) * sc)
    }

    /// 그린다: 위에 탭 줄, 가운데 전면판(그림이 없으면 기종 이름·기기가 없으면 안내 글), 아래 키 안내. 그린 사각형을 돌려준다
    pub fn draw(&mut self, c: &mut Canvas<'_>, f: &Font, sc: u32) -> (u32, u32, u32, u32) {
        let (sc, w, h) = Self::size(c, sc);
        let x = c.w.saturating_sub(w) / 2;
        let y = c.h.saturating_sub(h + 10 * sc); // 화면 아래 (MIDI 믹서와 같은 바닥 여백)
        c.fill_rect(x, y, w, h, 0x0018_181C);
        c.frame(x, y, w, h, BORDER);
        // 탭 줄
        let ty = y + 4 * sc;
        let mut tx = x + 6 * sc;
        self.geo = Geo { ok: true, px: x, py: y + TAB_H * sc, sc, tab_y: ty, tab_h: (TAB_H - 8) * sc, tabs: [(0, 0); MAX], file: (0, 0) };
        for i in 0..self.n {
            let mut nb = [0u8; 24];
            let label = tab_label(i, self.kinds[i], &mut nb);
            let tw = f.text_width(label) * sc + 24 * sc;
            let on = i == self.sel;
            c.fill_rect(tx, ty, tw, (TAB_H - 8) * sc, if on { SEL_BG } else { TITLE_BG });
            c.frame(tx, ty, tw, (TAB_H - 8) * sc, BORDER);
            c.text_s(f, tx + 12 * sc, ty + 4 * sc, label, if on { SEL_TEXT } else { TEXT }, None, sc);
            self.geo.tabs[i] = (tx, tw);
            tx += tw + 4 * sc;
        }
        // 탭 줄 오른쪽: FILE 단추 (연주 중인 기기 탭이면 멈춤 단추와 곡 이름·시간)
        if self.n > 0 {
            let here = self.playing_here();
            let lab = if here { crate::browse_ui::pick("멈춤", "STOP", "停止") } else { "FILE" };
            let bw = f.text_width(lab) * sc + 24 * sc;
            let bx = (x + w).saturating_sub(6 * sc + bw);
            let th = (TAB_H - 8) * sc;
            c.fill_rect(bx, ty, bw, th, if here { 0x00C0_4030 } else { 0x002F_8F4F });
            c.frame(bx, ty, bw, th, BORDER);
            c.text_s(f, bx + 12 * sc, ty + 4 * sc, lab, 0x00FF_FFFF, None, sc);
            self.geo.file = (bx, bw);
            if let Some((_, b, n, secs)) = self.play.filter(|_| here) {
                let tb = text20(format_args!("  PLAY {:02}:{:02}", (secs / 60).min(99), secs % 60));
                let tm = core::str::from_utf8(&tb).unwrap_or("").trim_end();
                let room = (bx.saturating_sub(tx + 12 * sc)) / sc;
                let tmw = f.text_width(tm);
                let name = fit(f, core::str::from_utf8(&b[..n]).unwrap_or(""), room.saturating_sub(tmw));
                let nw = (f.text_width(name) + tmw) * sc;
                let nx = bx.saturating_sub(10 * sc + nw);
                let nx = nx + c.text_s(f, nx, ty + 4 * sc, name, 0x00FF_9A1E, None, sc);
                c.text_s(f, nx, ty + 4 * sc, tm, 0x00FF_9A1E, None, sc);
            }
        }
        // 전면판 자리
        let (px, py) = (x, y + TAB_H * sc);
        c.fill_rect(px, py, w, PANEL_H * sc, BACK);
        let cur = self.sel.min(self.n.saturating_sub(1));
        let pic = if self.n > 0 { self.pic[cur] } else { None };
        if let Some((off, pw, ph)) = pic.filter(|&(o, pw, ph)| self.buf.len() >= o + (pw * ph * 4) as usize) {
            let (dw, dh) = (PANEL_W * sc, PANEL_H * sc);
            let n = (dw * dh) as usize;
            if self.scaled.len() >= n {
                // 늘리기는 여기서 하지 않는다 (`prep` 이 프레임마다 몇 줄씩). 다 만든 줄까지만 복사하고 나머지는 바탕색
                let key = (off, pw, ph, sc, c.bgr);
                if self.scaled_key != Some(key) {
                    (self.scaled_key, self.scaled_rows) = (Some(key), 0);
                }
                let rows = self.scaled_rows.min(dh);
                if rows > 0 {
                    let id = crate::damage::key(&[off as u32, pw, ph, sc, u32::from(c.bgr), rows]);
                    c.blit(px, py, dw, rows, &self.scaled[..(dw * rows) as usize], id);
                }
            } else {
                crate::status::draw_rgba_scaled(c, px, py, dw, dh, &self.buf[off..off + (pw * ph * 4) as usize], pw, ph, false, [0; 3], PANEL_BG, 0);
            }
            self.overlay(c, f, sc, (px, py), self.kinds[cur], self.live[cur]);
            self.draw_buttons(c, sc, (px, py));
            self.draw_knob(c, f, sc, (px, py), (off, pw, ph));
            for (i, &(kn, _)) in self.cur_cc_knobs().iter().enumerate() {
                let sel = self.on_cc() == Some(i);
                self.draw_dial(c, sc, (px, py), (off, pw, ph), kn, (u32::from(self.cc[i]) * 100 / 127) as u8, sel);
            }
        } else {
            let msg = if self.n == 0 {
                crate::browse_ui::pick(
                    "Home 을 눌러 음원을 고르세요",
                    "Press Home to pick a sound module",
                    "Home で音源を選んでください",
                )
            } else {
                tab_name(self.kinds[cur])
            };
            let msg = fit(f, msg, (w / sc).saturating_sub(24));
            let mw = f.text_width(msg) * sc;
            c.text_s(f, px + w.saturating_sub(mw) / 2, py + (PANEL_H / 2 - f.height / 2) * sc, msg, TEXT, None, sc);
        }
        // 키 안내 (단추가 있는 음원이면 단추 키와 고른 단추 이름도)
        let bs = self.cur_btns();
        let hint = if self.items() == 0 {
            let (ko, en, ja) = match self.n {
                4.. => ("1~4 번호 · Esc 닫기", "1-4 pick · Esc close", "1〜4 選択 · Esc 閉じる"),
                3 => ("1~3 번호 · Esc 닫기", "1-3 pick · Esc close", "1〜3 選択 · Esc 閉じる"),
                _ => ("1~2 번호 · Esc 닫기", "1-2 pick · Esc close", "1〜2 選択 · Esc 閉じる"),
            };
            crate::browse_ui::pick(ko, en, ja)
        } else {
            crate::browse_ui::pick(
                "Space 누르기 · \\ 잠금 · Esc 닫기",
                "Space press · \\ hold · Esc close",
                "Space 押す · \\ ロック · Esc 閉じる",
            )
        };
        // 파일 연주 키를 앞에 (연주 중인 기기 탭이면 다른 곡·멈춤)
        let fk = if self.n == 0 {
            ""
        } else if self.playing_here() {
            crate::browse_ui::pick("Home 음원 · Ins 목록 · PgUp/PgDn 곡 · Del 멈춤 · ", "Home module · Ins list · PgUp/PgDn song · Del stop · ", "Home 音源 · Ins リスト · PgUp/PgDn 曲 · Del 停止 · ")
        } else {
            crate::browse_ui::pick("Home 음원 · Ins 연주 목록 · ", "Home module · Ins playlist · ", "Home 音源 · Ins 演奏リスト · ")
        };
        let hy = y + (TAB_H + PANEL_H) * sc + 4 * sc;
        let fkw = c.text_s(f, x + 8 * sc, hy, fk, 0x00C8_C8D0, None, sc);
        let hint = fit(f, hint, (w / sc).saturating_sub(16 + 170 + fkw / sc));
        let hw = fkw + c.text_s(f, x + 8 * sc + fkw, hy, hint, 0x0096_96A0, None, sc);
        let mut gb = [0u8; 12];
        let mut cb = [0u8; 24];
        let name = if self.on_knob() {
            Some(gain_text(self.cur_vol(), &mut gb))
        } else if let Some(i) = self.on_cc() {
            let t = text20(format_args!("{} {}", self.cur_cc_knobs()[i].1, self.cc[i]));
            cb[..20].copy_from_slice(&t);
            core::str::from_utf8(&cb[..20]).ok().map(str::trim_end)
        } else {
            bs.get(self.cursor).map(|b| b.name)
        };
        let mut hw = hw;
        if self.hold {
            // 잠금 켜짐 표시 (주황 바탕)
            let lab = crate::browse_ui::pick("잠금", "HOLD", "ロック");
            let lx = x + 8 * sc + hw + 12 * sc;
            let lw = f.text_width(lab) * sc + 12 * sc;
            let ly = y + (TAB_H + PANEL_H) * sc + 2 * sc;
            c.fill_rect(lx, ly, lw, (HINT_H - 4) * sc, 0x00FF_9A1E);
            c.text_s(f, lx + 6 * sc, ly + sc, lab, 0x0000_0000, None, sc);
            hw += lw + 4 * sc;
        }
        if let Some(name) = name {
            let gx = x + 8 * sc + hw + 12 * sc;
            let gx = if self.on_knob() { gx + c.text_s(f, gx, y + (TAB_H + PANEL_H) * sc + 4 * sc, "GAIN ", 0x00FF_9A1E, None, sc) } else { gx };
            c.text_s(f, gx, y + (TAB_H + PANEL_H) * sc + 4 * sc, name, 0x00FF_9A1E, None, sc);
        }
        if let Some(at) = self.pick {
            self.draw_pick(c, f, sc, (x, y, w), at);
        }
        (x, y, w, h)
    }

    /// 그림 점 하나의 색 (그림 좌표 900×200 기준, 그림이 다른 크기면 비율로). 그림 밖이면 검정
    fn pic_px(&self, (off, pw, ph): (usize, u32, u32), x: u32, y: u32) -> u32 {
        let (sx, sy) = (x * pw / PANEL_W, y * ph / PANEL_H);
        let i = off + ((sy * pw + sx) * 4) as usize;
        match self.buf.get(i..i + 3) {
            Some(p) if sx < pw && sy < ph => u32::from(p[0]) << 16 | u32::from(p[1]) << 8 | u32::from(p[2]),
            _ => 0,
        }
    }

    /// 음량 손잡이: 그림의 바늘(위로 곧게)을 지우고 음량에 맞는 방향으로 다시 긋는다, 그림의 "+0.0 dB" 도 지금 값으로, 고르면 흰 동그라미
    fn draw_knob(&self, c: &mut Canvas<'_>, f: &Font, sc: u32, (px, py): (u32, u32), pic: (usize, u32, u32)) {
        let Some(kn) = self.cur_knob() else { return };
        self.draw_dial(c, sc, (px, py), pic, kn, self.cur_vol(), self.on_knob());
        let (cx, r) = (u32::from(kn.x), u32::from(kn.r));
        let _ = r;
        // dB 글: 그림 글 자리를 바탕색으로 덮고 지금 값
        if kn.lab_y != 0 {
            let ly = u32::from(kn.lab_y) + 14;
            let bg = self.pic_px(pic, cx.saturating_sub(30), ly);
            c.fill_rect(px + (cx - 28) * sc, py + (ly - 7) * sc, 56 * sc, 14 * sc, bg);
            let mut gb = [0u8; 12];
            let t = gain_text(self.cur_vol(), &mut gb);
            let tw = f.text_width(t);
            c.text_s(f, px + (cx - tw / 2) * sc, py + (ly - f.height / 2) * sc, t, kn.col, None, sc);
        }
    }

    /// 손잡이 하나: 그림의 바늘(위로 곧게)을 지우고 `val`(0~100)에 맞는 방향으로 다시 긋는다, `sel` 이면 흰 동그라미
    #[allow(clippy::too_many_arguments)]
    fn draw_dial(&self, c: &mut Canvas<'_>, sc: u32, (px, py): (u32, u32), pic: (usize, u32, u32), kn: Knob, val: u8, sel: bool) {
        let (cx, cy, r) = (u32::from(kn.x), u32::from(kn.y), u32::from(kn.r));
        // 그림 바늘 지우기: 줄마다 바로 왼쪽 점 색으로 (손잡이 면의 그러데이션을 따라감)
        for y in cy.saturating_sub(r * 95 / 100)..cy.saturating_sub(r * 20 / 100) {
            let col = self.pic_px(pic, cx.saturating_sub(4), y);
            c.fill_rect(px + (cx - 2) * sc, py + y * sc, 5 * sc, sc, col);
        }
        // 새 바늘: 안쪽 25% 부터 92% 까지 2 점 굵기
        let (s, k) = KNOB_DIR[usize::from(val.min(100))];
        let (s, k) = (i64::from(s), i64::from(k));
        let (ri, ro) = (i64::from(r) * 25 / 100, i64::from(r) * 92 / 100);
        for t in ri..=ro {
            let x = i64::from(cx) + s * t / 1024;
            let y = i64::from(cy) - k * t / 1024;
            if x > 0 && y > 0 {
                c.fill_rect(px + (x as u32 - 1) * sc, py + (y as u32 - 1) * sc, 2 * sc, 2 * sc, 0x00F0_F0F0);
            }
        }
        // 키보드로 고른 손잡이: 흰 동그라미 (반지름 r+5, 2 점 굵기)
        if sel {
            let rr = i64::from(r) + 5;
            let dot = |c: &mut Canvas<'_>, x: i64, y: i64| {
                let (x, y) = (i64::from(cx) + x, i64::from(cy) + y);
                if x > 0 && y > 0 {
                    c.fill_rect(px + (x as u32 - 1) * sc, py + (y as u32 - 1) * sc, 2 * sc, 2 * sc, 0x00E6_E6E6);
                }
            };
            // 가로·세로 둘 다로 훑어 빈틈 없는 동그라미
            for d in -rr..=rr {
                let e = isqrt(rr * rr - d * d);
                for (x, y) in [(d, e), (d, -e), (e, d), (-e, d)] {
                    dot(c, x, y);
                }
            }
        }
    }

    /// 단추 위에 얹는 것: 키보드로 고른 단추의 테두리, 눌린 단추(눌린 쪽 반)의 굵은 주황 테두리, 그림에 ◀▶ 표시가 없는 단추의 작은 화살표
    fn draw_buttons(&self, c: &mut Canvas<'_>, sc: u32, (px, py): (u32, u32)) {
        let held = self.held();
        for (i, b) in self.cur_btns().iter().enumerate() {
            let (bx, by, bw, bh) = (px + u32::from(b.x) * sc, py + u32::from(b.y) * sc, u32::from(b.w) * sc, u32::from(b.h) * sc);
            if b.mark {
                // ◀ ▶: 단추 안쪽 양끝에 작은 삼각형 (3 줄)
                for (cx, left) in [(bx + 4 * sc, true), (bx + bw - 7 * sc, false)] {
                    for dy in 0..5u32 {
                        let w = 3 - dy.abs_diff(2); // 가운데 줄이 가장 길다
                        let off = if left { 3 - w } else { 0 };
                        c.fill_rect(cx + off * sc, by + bh / 2 + dy * sc - 2 * sc, w * sc, sc, 0x00E6_E6E6);
                    }
                }
            }
            if i == self.cursor {
                c.frame(bx.saturating_sub(sc), by.saturating_sub(sc), bw + 2 * sc, bh + 2 * sc, 0x00E6_E6E6);
            }
            let (lo, hi) = (held >> b.l & 1 != 0, held >> b.r & 1 != 0);
            if lo || hi {
                // 쌍이면 눌린 쪽 반만(둘 다 눌리면 — 잠금으로 같이 누름 — 단추 전체), 한 개짜리는 단추 전체
                let (hx, hw) = if b.single() || (lo && hi) {
                    (bx, bw)
                } else if lo {
                    (bx, bw / 2)
                } else {
                    (bx + bw / 2, bw - bw / 2)
                };
                c.frame(hx, by, hw, bh, 0x00FF_9A1E);
                c.frame(hx + sc, by + sc, hw.saturating_sub(2 * sc), bh.saturating_sub(2 * sc), 0x00FF_9A1E);
            }
        }
    }

    /// 그림 위에 읽은 값을 얹는다: 견본 LCD 글·VOICES 수를 지우고 코어가 내준 값(글자·점 화면·목소리 수)을 그린다. 못 읽는 값은 지우기만(목소리 수는 "---")
    fn overlay(&self, c: &mut Canvas<'_>, f: &Font, sc: u32, (px, py): (u32, u32), kind: DevSound, live: Live) {
        let Some(sp) = spots(kind) else { return };
        let r = |c: &mut Canvas<'_>, (x, y, w, h): (u32, u32, u32, u32), col: u32| c.fill_rect(px + x * sc, py + y * sc, w * sc, h * sc, col);
        if let Some(lcd) = sp.lcd {
            r(c, lcd, sp.lcd_bg);
        }
        if let Some((x, y, w, h, bg)) = sp.meter {
            r(c, (x, y, w, h), bg);
            // 파트 막대 1~8·R: 아래 글자, 위로 마디 막대 (마디 3 + 틈 1)
            if let Some((lv, n, _)) = live.meter {
                let n = usize::from(n.clamp(1, 16));
                let bw = w / n as u32;
                let lab = f.height;
                let top = y + 4;
                let full = h.saturating_sub(lab + 6);
                // 색: 켜진 마디·위 세 마디·꺼진 마디 (GM 은 그림의 LCD 글 색)
                let (on_c, hi_c, off_c) = match kind {
                    DevSound::Fm => (0x00FF_C070, 0x00FF_E0A0, 0x003A_2810),
                    DevSound::Sf2 => (0x007F_D8FF, 0x00C0_F0FF, 0x0016_3644),
                    DevSound::UsbOut => (0x00B8_F070, 0x00E0_FFB0, 0x0024_3414),
                    DevSound::MidRec => (0x00FF_9080, 0x00FF_C8B8, 0x0040_1A18),
                    _ => (0x0040_D860, 0x00F0_C030, 0x0024_2A26),
                };
                for (i, &v) in lv[..n].iter().enumerate() {
                    let bx = x + i as u32 * bw;
                    // 이름: 9 개면 1~8·R, 16 개면 채널 1~16
                    let mut nb = [0u8; 2];
                    let name: &[u8] = if n == 9 {
                        &b"12345678R"[i..=i]
                    } else if i < 9 {
                        nb[0] = b'1' + i as u8;
                        &nb[..1]
                    } else {
                        nb = [b'1', b'0' + (i as u8 - 9)];
                        &nb
                    };
                    let name = core::str::from_utf8(name).unwrap_or("?");
                    let tw = f.text_width(name);
                    c.text_s(f, px + (bx + bw.saturating_sub(tw) / 2) * sc, py + (y + h - lab - 1) * sc, name, 0x0080_8890, None, sc);
                    let segs = full / 4;
                    let on = (u32::from(v.min(127)) * segs).div_ceil(127);
                    for k in 0..segs {
                        let col = if k < on { if k + 3 >= segs { hi_c } else { on_c } } else { off_c };
                        let sy = top + full - (k + 1) * 4;
                        c.fill_rect(px + (bx + 3) * sc, py + sy * sc, bw.saturating_sub(6) * sc, 3 * sc, col);
                    }
                }
            }
        }
        // MIDI 표시등: 꺼져 있으면 그림의 켜진 불을 어둡게 덮는다 (켜지면 그림 그대로)
        if let (Some((_, _, false)), Some((lx, ly))) = (live.meter, midi_led(kind)) {
            for dy in 0..11u32 {
                let d = dy as i32 - 5;
                let half = (25 - d * d).max(0).isqrt() as u32;
                c.fill_rect(px + (lx - half) * sc, py + (ly - 5 + dy) * sc, (half * 2 + 1) * sc, sc, 0x001E_3A22);
            }
        }
        // 둘째 불·왼쪽 상태 창 (USB OUT·녹음기): 꺼져 있으면 그림의 켜진 모습을 어둡게
        if live.lamp == Some(false) && matches!(kind, DevSound::UsbOut | DevSound::MidRec) {
            for dy in 0..11u32 {
                let d = dy as i32 - 5;
                let half = (25 - d * d).max(0).isqrt() as u32;
                c.fill_rect(px + (600 - half) * sc, py + (95 + dy) * sc, (half * 2 + 1) * sc, sc, 0x0030_2A26);
            }
            if kind == DevSound::MidRec {
                for dy in 0..37u32 {
                    let d = dy as i32 - 18;
                    let half = (324 - d * d).max(0).isqrt() as u32;
                    c.fill_rect(px + (76 - half) * sc, py + (52 + dy) * sc, (half * 2 + 1) * sc, sc, 0x004A_1410);
                }
            } else {
                r(c, (41, 53, 70, 34), 0x000C_160A);
                let tw = f.text_width("--");
                c.text_s(f, px + (76 - tw / 2) * sc, py + (70 - f.height / 2) * sc, "--", 0x0040_503A, None, sc);
            }
        }
        // 지금 소리 내는 목소리 수 (못 읽으면 "---"). 음원 없는 기계는 칸이 없음
        let (vx, vy, vw, vh) = sp.voices;
        if vw > 0 {
            r(c, sp.voices, 0x0012_1212);
        let mut nb = *b"---";
        if let Some(n) = live.voices {
            nb = [b'0' + n / 100 % 10, b'0' + n / 10 % 10, b'0' + n % 10];
        }
        let num = core::str::from_utf8(&nb).unwrap_or("---");
        let dw = f.text_width(num) * 2 * sc;
        c.text_s(f, px + (vx + vw / 2) * sc - dw / 2, py + (vy + vh / 2 - f.height) * sc, num, 0x00FF_9A1E, None, 2 * sc);
        }
        let Some((lx, ly, lw, lh)) = sp.lcd else { return };
        if kind == DevSound::Jv1080 {
            Self::draw_clcd(c, f, sc, (px, py), (lx, ly, lw, lh), live, (JV_LCD_INK, JV_LCD_CELL));
            return;
        }
        if kind == DevSound::Xv3080 {
            Self::draw_clcd(c, f, sc, (px, py), (lx, ly, lw, lh), live, (XV_LCD.1, XV_LCD.2));
            return;
        }
        if kind == DevSound::Mv30 {
            Self::draw_wide(c, f, sc, (px, py), (lx, ly, lw, lh), live);
            return;
        }
        if matches!(kind, DevSound::Fm | DevSound::Sf2 | DevSound::UsbOut | DevSound::MidRec) {
            // GM: 윗줄 이름 한 줄 (1 배, 그림 글 색)
            if let Some((text, _)) = live.text {
                let s = core::str::from_utf8(&text).unwrap_or("").trim_end();
                let col = match kind {
                    DevSound::Fm => 0x00FF_C070,
                    DevSound::UsbOut => 0x00B8_F070,
                    DevSound::MidRec => 0x00FF_9080,
                    _ => 0x007F_D8FF,
                };
                c.text_s(f, px + (lx + 8) * sc, py + (ly + lh.saturating_sub(f.height) / 2) * sc, s, col, None, sc);
            }
            return;
        }
        if matches!(kind, DevSound::Mt32 | DevSound::Cm64) {
            // MT-32·CM-64: 실물처럼 한 줄 20 칸 — 칸마다 한 글자를 가운데에, 빈 칸은 살짝 어둡게 (LCD 점 칸 모양)
            if let Some((text, _)) = live.text {
                let cw = (lw - 8) / 20;
                let (x0, ch) = (lx + (lw - cw * 20) / 2, (lh - 8).min(f.height + 4));
                let y0 = ly + (lh - ch) / 2;
                for (i, &b) in text.iter().enumerate() {
                    let cx = x0 + i as u32 * cw;
                    c.fill_rect(px + (cx + 1) * sc, py + y0 * sc, (cw - 2) * sc, ch * sc, 0x0072_9F1C);
                    let g = [if b.is_ascii_graphic() { b } else { b' ' }];
                    let g = core::str::from_utf8(&g).unwrap_or(" ");
                    let gw = f.text_width(g);
                    c.text_s(f, px + (cx + cw.saturating_sub(gw) / 2) * sc, py + (y0 + (ch - f.height) / 2) * sc, g, 0x0010_1A04, None, sc);
                }
            }
            return;
        }
        if let Some((text, dots)) = live.text {
            // 글자: 칸 폭 = 글자 폭 × 2 (그림 폭에 안 들어가면 1 배)
            let s = core::str::from_utf8(&text).unwrap_or("").trim_end();
            let k = if (f.text_width(s) * 2 + 20) <= lw { 2 } else { 1 };
            c.text_s(f, px + (lx + 10) * sc, py + (ly + 8) * sc, s, 0x0000_0000, None, k * sc);
            // 16×16 점 그림: 점 2×2, 칸 3 (비트 15 = 왼쪽), 오른쪽 아래
            let (dx, dy) = (lx + lw - 10 - 48, ly + 36);
            for (row, bits) in dots.iter().enumerate() {
                for col in 0..16u32 {
                    if bits & (0x8000 >> col) != 0 {
                        c.fill_rect(px + (dx + col * 3) * sc, py + (dy + row as u32 * 3) * sc, 2 * sc, 2 * sc, 0x0000_0000);
                    }
                }
            }
        }
        if let Some((gw, gh, bits)) = live.gfx {
            // 점 화면: 칸 안에 들어가는 가장 큰 정수 배율로 가운데에 (가로로 이어진 켜진 점은 한 번에 칠한다)
            let (gw, gh) = (u32::from(gw).min(160), u32::from(gh).min(64));
            if gw == 0 || gh == 0 {
                return;
            }
            let k = (lw / gw).min(lh / gh).max(1);
            let (ox, oy) = (lx + lw.saturating_sub(gw * k) / 2, ly + lh.saturating_sub(gh * k) / 2);
            let lit = |x: u32, y: u32| bits[y as usize * msx_core::gs::GFX_STRIDE + x as usize / 8] & (0x80 >> (x % 8)) != 0;
            for y in 0..gh {
                let mut x = 0;
                while x < gw {
                    if !lit(x, y) {
                        x += 1;
                        continue;
                    }
                    let s = x;
                    while x < gw && lit(x, y) {
                        x += 1;
                    }
                    c.fill_rect(px + (ox + s * k) * sc, py + (oy + y * k) * sc, (x - s) * k * sc, k * sc, 0x0000_0000);
                }
            }
        }
    }
}

impl FrontWin<'_> {
    /// JV-1080 글자 LCD: 두 줄 × 40 칸. 칸마다 글자를 가운데에, 빈 칸은 점 칸 모양으로 살짝 어둡게, 글자 0~7 은 사용자 글꼴(5×8 점)을 점으로.
    /// 값을 아직 못 받았으면(롬을 읽는 중 등) 윗줄에 `text` 20 글자 (LOADING %)
    /// `(ink, cell)` = 글자 색·빈 칸 색 (JV-1080·XV-3080 그림마다)
    fn draw_clcd(c: &mut Canvas<'_>, f: &Font, sc: u32, (px, py): (u32, u32), (lx, ly, lw, lh): (u32, u32, u32, u32), live: Live, (ink, cell): (u32, u32)) {
        let mut rows = [[b' '; 40]; 2];
        let mut cg = [0u8; 64];
        if let Some((t, g)) = live.clcd {
            rows[0].copy_from_slice(&t[..40]);
            rows[1].copy_from_slice(&t[40..]);
            cg = g;
        } else if let Some((t, _)) = live.text {
            rows[0][..20].copy_from_slice(&t);
        } else {
            return;
        }
        let cw = (lw - 8) / 40;
        let ch = (f.height + 4).min(lh / 2 - 6);
        let x0 = lx + (lw - cw * 40) / 2;
        let gap = 10;
        let y0 = ly + lh.saturating_sub(ch * 2 + gap) / 2;
        // 칸 바탕을 먼저 모두 깔고 글자를 얹는다 (넓은 글자 M·W 가 옆 칸 바탕에 잘리지 않게)
        for r in 0..2u32 {
            for i in 0..40u32 {
                c.fill_rect(px + (x0 + i * cw) * sc, py + (y0 + r * (ch + gap)) * sc, (cw - 1) * sc, ch * sc, cell);
            }
        }
        for (r, row) in rows.iter().enumerate() {
            let y = y0 + r as u32 * (ch + gap);
            for (i, &b) in row.iter().enumerate() {
                let cx = x0 + i as u32 * cw;
                if b < 8 {
                    // 사용자 글꼴: 8 줄 × 5 점, 점 폭 1 · 높이 ch/8
                    let dh = (ch / 8).max(1);
                    let oy = y + (ch - dh * 8) / 2;
                    let ox = cx + (cw - 1).saturating_sub(5) / 2;
                    for (gy, &bits) in cg[usize::from(b) * 8..usize::from(b) * 8 + 8].iter().enumerate() {
                        for gx in 0..5u32 {
                            if bits & (0x10 >> gx) != 0 {
                                c.fill_rect(px + (ox + gx) * sc, py + (oy + gy as u32 * dh) * sc, sc, dh * sc, ink);
                            }
                        }
                    }
                    continue;
                }
                if b == b' ' || !b.is_ascii_graphic() {
                    continue;
                }
                let g = [b];
                let g = core::str::from_utf8(&g).unwrap_or(" ");
                let gw = f.text_width(g);
                c.text_s(f, px + (cx + (cw - 1) / 2).saturating_sub(gw / 2) * sc, py + (y + ch.saturating_sub(f.height) / 2) * sc, g, ink, None, sc);
            }
        }
    }

    /// MV-30 점 화면 (240×64): LCD 칸 폭에 맞춰 늘려 그린다 (점 `x` 는 칸의 `x * lw / 240` ~ `(x + 1) * lw / 240`, 가로로 이어진 켜진 점은 한 번에).
    /// 그림을 아직 못 받았으면(롬을 읽는 중) 윗줄에 `text` 20 글자 (LOADING %). 바뀐 때만 불린다 (`Live` 가 바뀐 횟수를 품고 있어 같으면 다시 안 그림)
    fn draw_wide(c: &mut Canvas<'_>, f: &Font, sc: u32, (px, py): (u32, u32), (lx, ly, lw, lh): (u32, u32, u32, u32), live: Live) {
        use msx_core::gs::{WIDE_H, WIDE_STRIDE, WIDE_W};
        let Some((_, bits)) = live.wide else {
            if let Some((t, _)) = live.text {
                let s = core::str::from_utf8(&t).unwrap_or("").trim_end();
                c.text_s(f, px + (lx + 10) * sc, py + (ly + 8) * sc, s, MV_LCD.1, None, 2 * sc);
            }
            return;
        };
        let (w, h) = (WIDE_W as u32, WIDE_H as u32);
        // 가로·세로 같은 배율 (점이 네모나게), 칸 가운데
        let k100 = (lw * 100 / w).min(lh * 100 / h).max(100);
        let (dw, dh) = (w * k100 / 100, h * k100 / 100);
        let (ox, oy) = (lx + lw.saturating_sub(dw) / 2, ly + lh.saturating_sub(dh) / 2);
        let sx = |x: u32| ox + x * dw / w;
        let sy = |y: u32| oy + y * dh / h;
        let lit = |x: u32, y: u32| bits[y as usize * WIDE_STRIDE + x as usize / 8] & (0x80 >> (x % 8)) != 0;
        for y in 0..h {
            let (y0, y1) = (sy(y), sy(y + 1));
            let mut x = 0;
            while x < w {
                if !lit(x, y) {
                    x += 1;
                    continue;
                }
                let s = x;
                while x < w && lit(x, y) {
                    x += 1;
                }
                let (x0, x1) = (sx(s), sx(x));
                c.fill_rect(px + x0 * sc, py + y0 * sc, (x1 - x0).max(1) * sc, (y1 - y0).max(1) * sc, MV_LCD.1);
            }
        }
    }
}

/// "1 SC-55" 꼴 탭 글
fn tab_label(i: usize, s: DevSound, buf: &mut [u8; 24]) -> &str {
    let name = tab_name(s).as_bytes();
    let n = name.len().min(20);
    buf[0] = b'1' + (i as u8).min(8);
    buf[1] = b' ';
    buf[2..2 + n].copy_from_slice(&name[..n]);
    core::str::from_utf8(&buf[..2 + n]).unwrap_or("?")
}


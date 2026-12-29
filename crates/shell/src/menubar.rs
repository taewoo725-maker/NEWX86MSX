// made in Kim.T.W. 수정일 : 2026-12-28
//! 메뉴 막대(파일·실행·옵션·도구·도움말) — 9.0.23 `kernel/fe.c` 의 `m_file`·`m_run`·`m_options`·`m_tools`·`m_help`·`m_media`·`m_cart1~8`·`m_diska/b`·
//! `m_tape`·`m_hd`·`m_prn`·`m_system`·특수 카트리지 메뉴(`sp_menu`, `msx_core::spcat` 표)의 구조와 키·마우스 조작.
//!
//! 펌웨어·화면을 모르는 순수한 부분이라 호스트에서 시험한다: 메뉴 트리([`items`])·탐색 상태([`MenuBar`])·자리 계산·그리기.
//! 항목이 고르면 [`Ev::Act`] 로 [`Act`] 를 돌려주고, 하는 일은 `main.rs` 의 동작 처리가 한다. 지금 상태(체크 표시·막은 항목·현재 파일 이름·단축키 글)는
//! 부르는 쪽이 [`Env`] 로 알려 준다.
//!
//! 조작 (9.0.23 `menu_key`·`menu_mouse` 와 같은 뜻): ↑↓ 항목 · →/Enter 하위 메뉴 열기 또는 고르기 · ← 한 단계 위(맨 위에서는 앞 메뉴) ·
//! Esc 한 단계 닫기(맨 위에서는 메뉴 막대 닫기) · 마우스: 가리키면 그 줄 선택, 왼쪽 단추 = 고르기(하위 메뉴면 열기), 오른쪽 단추 = Esc, 밖을 누르면 닫기.

use crate::act::Act;
use crate::font::Font;
use crate::lang::{S, tr};
use crate::overlay::{Canvas, Key};
use crate::status::{self, col};
use msx_core::spcat;

#[path = "menurail.rs"]
mod rail;

/// 메뉴 종류 (9.0.23 `MENU(m_xxx, …)` 한 개)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    File,
    Run,
    Options,
    Tools,
    Help,
    Media,
    /// 카트리지 슬롯 n (0~7)
    Cart(u8),
    /// 특수 카트리지 목록: (슬롯, `spcat` 묶음 번호 — 0 = 맨 위)
    Special(u8, u8),
    /// 디스크 드라이브 (0 = A, 1 = B)
    Disk(u8),
    Tape,
    Hard,
    HardIns,
    HardEj,
    Vhd,
    /// 테이프 안 파일 목록 (9.0.23 `m_tpos`, 최대 16줄)
    TapePos,
    Print,
    Speed,
    Sound,
    /// 옵션 > 화면 (화면 · 효과)
    Screen,
    /// 옵션 > MIDI (MIDI · MIDI 믹서)
    Midi,
    /// 옵션 > 네트워크 (무선 · 유선 — 그 카트리지가 꽂혀 있을 때만 줄이 보임)
    Network,
    System,
    /// 최근 파일 (9.0.23 `m_rc0`~`m_rc10`: 메뉴 번호 = `recent::kind_of_menu` 의 0~10)
    Recent(u8),
}

/// 줄 글: 번역 문구나 고정 글
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    S(S),
    Text(&'static str),
}

impl Label {
    pub fn text(self) -> &'static str {
        match self {
            Label::S(s) => tr(s),
            Label::Text(t) => t,
        }
    }
}

/// 고를 수 없고 지금 상태만 보여 주는 줄 (9.0.23 `A_INFO_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Info {
    Cart(u8),
    Disk(u8),
    Tape,
    Hard(u8),
    Volume,
    /// 값 없는 안내 줄 (특수 카트리지 표의 "아직 X86MSX 에 없음" 칸)
    Blank,
}

/// 미디어 메뉴의 "슬롯" 줄: 슬롯 창
fn a_slots() -> Item {
    Item::Act(
        Label::Text(match crate::lang::get() {
            0 => "카트리지",
            2 => "カートリッジ",
            _ => "Cartridge",
        }),
        Act::Slots,
    )
}

/// 미디어 메뉴의 "디스크" 줄: 디스크 창 (드라이브 A·B 두 줄 대신)
fn a_disks() -> Item {
    Item::Act(
        Label::Text(match crate::lang::get() {
            0 => "디스크",
            2 => "ディスク",
            _ => "Disk",
        }),
        Act::Disks,
    )
}

/// 미디어 메뉴의 "하드 디스크" 줄: 하드 디스크 창 (넣기·꺼내기·가상 하드 세 부메뉴 대신)
fn a_hard() -> Item {
    Item::Act(
        Label::Text(match crate::lang::get() {
            0 => "하드 디스크",
            2 => "ハードディスク",
            _ => "Hard Disk",
        }),
        Act::HardWin,
    )
}

/// 미디어 메뉴의 "카세트" 줄: 카세트 창 (넣기·꺼내기·되감기·위치 부메뉴 대신)
fn a_tape() -> Item {
    Item::Act(
        Label::Text(match crate::lang::get() {
            0 => "카세트",
            2 => "カセット",
            _ => "Cassette",
        }),
        Act::TapeWin,
    )
}

/// 메뉴 한 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Act(Label, Act),
    Sub(Label, Menu),
    Info(Label, Info),
    Sep,
}

/// 한 메뉴의 줄 수 한도 (특수 카트리지 맨 위가 가장 많음)
pub const MAX_ITEMS: usize = 48;
/// 열린 단계 한도 (파일 ▶ 미디어 ▶ 카트리지 ▶ 특수 ▶ 묶음 ▶ 묶음 ▶ …)
pub const MAX_DEPTH: usize = 8;
/// 메뉴 막대 칸 (파일·실행·옵션·도구·도움말)
pub const BAR: [Menu; 5] = [
    Menu::File,
    Menu::Run,
    Menu::Options,
    Menu::Tools,
    Menu::Help,
];

/// 막대 칸 이름
pub fn bar_label(i: usize) -> &'static str {
    tr([
        S::MbMFile,
        S::MbMRun,
        S::MbMOptions,
        S::MbMTools,
        S::MbMHelp,
    ][i % 5])
}

/// 테이프 안 파일 줄 수 (9.0.23 `TAPE_POS_N`)
pub const TAPE_POS_N: usize = 16;

pub const VHD_NAMES: [&str; 6] = ["C:", "D:", "E:", "F:", "G:", "H:"];

/// 메뉴 `m` 의 줄들을 `out` 에 채우고 줄 수를 돌려준다.
pub fn items(m: Menu, out: &mut [Item; MAX_ITEMS]) -> usize {
    use Item::{Act as A, Info as I, Sep, Sub};
    let a = |s: S, act: Act| A(Label::S(s), act);
    let sub = |s: S, m: Menu| Sub(Label::S(s), m);
    let list: &[Item] = match m {
        Menu::File => &[
            sub(S::MbOvMedia, Menu::Media),
            Sep,
            a(S::MbQuickSave, Act::QuickSave),
            a(S::MbQuickLoad, Act::QuickLoad),
            Sep,
            a(S::MbScreenshot, Act::Screenshot),
            a(S::MbAudioCapture, Act::AudioRec),
            a(S::MbVidRec, Act::VidRec),
            sub(S::MbPrinter, Menu::Print),
            Sep,
            a(S::MbBasMenu, Act::BasConv),
            Sep,
            a(S::MbUsbEject, Act::UsbEject),
            a(S::MbRebootPc, Act::Reboot),
            a(S::MbExit, Act::Exit),
        ],
        Menu::Run => &[
            a(S::MbOvMachsel, Act::MachineSel),
            Sep,
            a(S::MbRunPause, Act::RunPause),
            Sep,
            a(S::MbHardReset, Act::HardReset),
            a(S::MbSoftReset, Act::SoftReset),
            a(S::MbFullReset, Act::FullReset),
            a(S::MbResetCtrl, Act::ResetCtrl),
            // 속도 ▶ (9.0.23 m_speed — 9.0.23 은 도구 막대에 붙음. 마스터님 지시 2026-12-02 로 다시 넣음)
            Sep,
            sub(S::MbOvSpeed, Menu::Speed),
        ],
        Menu::Options => &[
            A(
                Label::Text(crate::browse_ui::pick("속성", "Properties", "プロパティ")),
                Act::PropsEmu,
            ),
            sub(S::MbMNetwork, Menu::Network),
            Sub(
                Label::Text(crate::browse_ui::pick("화면", "Screen", "画面")),
                Menu::Screen,
            ),
            sub(S::MbSound, Menu::Sound),
            a(S::MbOutput, Act::PropsOutput),
            sub(S::MbMidi, Menu::Midi),
            Sep,
            A(
                Label::Text(crate::browse_ui::pick(
                    "언어·글꼴",
                    "Language / Font",
                    "言語・フォント",
                )),
                Act::LangWin,
            ),
        ],
        // 옵션 > MIDI: MIDI 설정 창 · MIDI 믹서
        Menu::Midi => &[
            a(S::MbMidi, Act::PropsMidi),
            a(S::MbMidiMixerMenu, Act::MidiMix),
            A(
                Label::Text(crate::browse_ui::pick(
                    "MIDI 전면창",
                    "MIDI front panel",
                    "MIDI フロントパネル",
                )),
                Act::MidiFront,
            ),
        ],
        Menu::Network => &[
            a(S::MbNetWifi, Act::NetWifi),
            a(S::MbNetWired, Act::NetWired),
        ],
        Menu::Screen => &[
            a(S::MbVideo, Act::PropsVideo),
            a(S::MbEffects, Act::PropsEffects),
        ],
        Menu::Tools => &[
            a(S::MbMachineEditor, Act::MachineEdit),
            a(S::MbShortcutEditor, Act::ScEdit),
            a(S::MbKeymapEditor, Act::KeymapEdit),
            Sep,
            a(S::MbInputDev, Act::PropsKb),
        ],
        Menu::Help => &[
            a(S::MbHelpMenu, Act::Help),
            a(S::MbDbWin, Act::GameDb),
            sub(S::MbMSystem, Menu::System),
            Sep,
            a(S::MbAbout, Act::About),
        ],
        // 시험판에도 "진단" 줄은 두지 않음 (사용자 결정 2026-12-07)
        Menu::System => &[
            a(S::MbSysview, Act::SysView),
            a(S::MbInspect, Act::Inspect),
            a(S::MbDiskCopy, Act::DiskCopy),
            Sep,
            a(S::MbImageMake, Act::ImageMake),
            a(S::MbUsbGrow, Act::UsbGrow),
        ],
        Menu::Media => &[
            sub(S::MbCart1, Menu::Cart(0)),
            sub(S::MbCart2, Menu::Cart(1)),
            sub(S::MbCart3, Menu::Cart(2)),
            sub(S::MbCart4, Menu::Cart(3)),
            sub(S::MbCart5, Menu::Cart(4)),
            sub(S::MbCart6, Menu::Cart(5)),
            sub(S::MbCart7, Menu::Cart(6)),
            sub(S::MbCart8, Menu::Cart(7)),
            Sep,
            sub(S::MbDiskA, Menu::Disk(0)),
            sub(S::MbDiskB, Menu::Disk(1)),
            sub(S::MbHarddisk, Menu::Hard),
            Sep,
            sub(S::MbCassette, Menu::Tape),
            Sep,
            a(S::MbEjectAll, Act::EjectAll),
        ],
        Menu::Cart(n) => {
            let n = n.min(7);
            // 슬롯 1·2(0·1)는 "삽입 후 리셋" 도 있다 (9.0.23 m_cart1·m_cart2)
            let mut c = 0usize;
            out[c] = a(S::MbInsert, Act::CartInsert(n));
            c += 1;
            out[c] = sub(S::PrRecent, Menu::Recent(crate::recent::menu_of_cart(n)));
            c += 1;
            out[c] = sub(S::MbInsertSpecial, Menu::Special(n, spcat::SPG_ROOT));
            c += 1;
            out[c] = a(S::MbEject, Act::CartEject(n));
            c += 1;
            out[c] = a(S::MbDbRegister, Act::DbRegister(n));
            c += 1;
            if n < 2 {
                out[c] = a(S::MbResetAfterInsert, Act::ResetAfterInsert);
                c += 1;
            }
            out[c] = Sep;
            c += 1;
            out[c] = I(Label::S(S::MbCurRom), Info::Cart(n));
            return c + 1;
        }
        Menu::Disk(n) => {
            let n = n.min(1);
            &[
                // 9.0.23 m_diska·m_diskb 차례: 넣기, 디렉토리 넣기, 최근 파일, 다음 디스크 … (대조 점검 45번)
                a(S::MbInsert, Act::DiskInsert(n)),
                a(S::MbInsertDir, Act::DiskDir(n)),
                sub(S::PrRecent, Menu::Recent(4 + n)),
                a(S::MbDiskNext, Act::DiskNext(n)),
                a(S::MbEject, Act::DiskEject(n)),
                a(S::MbWriteProtect, Act::DiskWp(n)),
                a(S::MbResetAfterInsert, Act::DiskResetAfter),
                Sep,
                I(Label::S(S::MbCurDisk), Info::Disk(n)),
            ]
        }
        Menu::Tape => &[
            a(S::MbInsert, Act::TapeInsert),
            sub(S::PrRecent, Menu::Recent(6)),
            a(S::MbTapeNew, Act::TapeNew),
            a(S::MbEject, Act::TapeEject),
            a(S::MbRewind, Act::TapeRewind),
            sub(S::MbTapePosg, Menu::TapePos),
            Sep,
            I(Label::S(S::MbCurTape), Info::Tape),
        ],
        Menu::Hard => &[
            // 하드는 "삽입" 대신 "마운트" (카트리지·디스크·테이프는 삽입 그대로)
            Sub(
                Label::Text(crate::browse_ui::pick("마운트", "Mount", "マウント")),
                Menu::HardIns,
            ),
            sub(S::MbEject, Menu::HardEj),
            Sep,
            I(Label::S(S::MbCurHd), Info::Hard(0)),
            I(Label::S(S::MbCurHd2), Info::Hard(1)),
            Sep,
            sub(S::MbVhdMenu, Menu::Vhd),
        ],
        Menu::HardIns => &[
            a(S::MbCurHd, Act::HdInsert(0)),
            a(S::MbCurHd2, Act::HdInsert(1)),
            Sep,
            A(
                Label::Text(crate::browse_ui::pick(
                    "마운트 후 리셋",
                    "Reset after mount",
                    "マウント後にリセット",
                )),
                Act::HdResetInsert,
            ),
        ],
        Menu::HardEj => &[
            a(S::MbCurHd, Act::HdEject(0)),
            a(S::MbCurHd2, Act::HdEject(1)),
            Sep,
            a(S::MbHdResetEj, Act::HdResetEject),
        ],
        Menu::Vhd => &[
            A(Label::Text(VHD_NAMES[0]), Act::Vhd(0)),
            A(Label::Text(VHD_NAMES[1]), Act::Vhd(1)),
            A(Label::Text(VHD_NAMES[2]), Act::Vhd(2)),
            A(Label::Text(VHD_NAMES[3]), Act::Vhd(3)),
            A(Label::Text(VHD_NAMES[4]), Act::Vhd(4)),
            A(Label::Text(VHD_NAMES[5]), Act::Vhd(5)),
            Sep,
            a(S::MbVhdResetIns, Act::VhdResetInsert),
        ],
        Menu::Print => &[
            a(S::MbPrnOff, Act::PrnOff),
            a(S::MbPrnText, Act::PrnText),
            a(S::MbPrnRaw, Act::PrnRaw),
            Sep,
            a(S::MbPrnEnd, Act::PrnEnd),
            Sep,
            a(S::MbPrnPopOff, Act::PrnPop(0)),
            a(S::MbPrnPopPage, Act::PrnPop(1)),
            a(S::MbPrnPopIdle, Act::PrnPop(2)),
            Sep,
            a(S::MbPrnView, Act::PrnView),
            a(S::MbPrnTear, Act::PrnTear),
        ],
        // 9.0.23 m_tpos: 줄 16개 (글은 `Env::act_text` 가 "> 이름  (종류)" 로 바꿔 보임, 파일이 없는 줄은 `Env::hidden` 으로 숨김)
        Menu::TapePos => {
            for (i, o) in out.iter_mut().take(TAPE_POS_N).enumerate() {
                *o = a(S::MbTapePosg, Act::TapePos(i as u8));
            }
            return TAPE_POS_N;
        }
        Menu::Speed => &[
            a(S::MbSpeedNormal, Act::SpeedNormal),
            a(S::MbOvX2, Act::Speed2x),
            a(S::MbOvX4, Act::Speed4x),
            a(S::MbSpeedMaxOn, Act::SpeedMax),
            Sep,
            a(S::MbSpeedUp, Act::SpeedUp),
            a(S::MbSpeedDown, Act::SpeedDown),
        ],
        // 9.0.23 m_sound: 소리 설정, 구분선, 음량 올리기·내리기·무음, 구분선, 음량 정보 줄 (스테레오는 단축키 RAlt+F9 만 — 대조 점검 44번)
        Menu::Sound => &[
            a(S::MbSoundSet, Act::PropsSound),
            a(S::MbMixerMenu, Act::PropsMix),
            A(
                Label::Text(crate::browse_ui::pick("세부 믹서…", "Detail mixer…", "詳細ミキサー…")),
                Act::LineMix,
            ),
            Sep,
            a(S::MbVolUp, Act::VolUp),
            a(S::MbVolDown, Act::VolDown),
            a(S::MbMute, Act::Mute),
            Sep,
            I(Label::S(S::PrVolume), Info::Volume),
        ],
        Menu::Special(slot, g) => return special_items(slot, g, out),
        Menu::Recent(k) => {
            // 9.0.23 RECENT_MENU: 8 줄 (글은 `Env::act_text` 가 파일 이름으로 바꿔 보임, 빈 칸은 막음)
            for (i, o) in out.iter_mut().take(crate::recent::N).enumerate() {
                *o = a(S::RecEmpty, Act::Recent(k, i as u8));
            }
            return crate::recent::N;
        }
    };
    let mut n = list.len().min(MAX_ITEMS);
    out[..n].copy_from_slice(&list[..n]);
    // 옵션 > 카메라: USB 카메라가 있을 때만, 구분선 앞에
    if m == Menu::Options
        && crate::camwin::present()
        && n < MAX_ITEMS
        && let Some(at) = out[..n].iter().position(|i| *i == Sep)
    {
        out.copy_within(at..n, at + 1);
        out[at] = A(
            Label::Text(crate::browse_ui::pick("카메라", "Camera", "カメラ")),
            Act::Camera,
        );
        n += 1;
    }
    n
}

/// 특수 카트리지 목록의 한 묶음 (9.0.23 `sp_menu_build`): 묶음 안의 줄과 하위 묶음을 `pos` 순으로, `sep_after` 면 뒤에 구분선(맨 끝 구분선은 뺌)
fn special_items(slot: u8, g: u8, out: &mut [Item; MAX_ITEMS]) -> usize {
    // (pos, 묶음이면 번호+1, 줄 번호, 구분선)
    let mut key = [(0u8, 0u8, 0u8, false); MAX_ITEMS];
    let mut k = 0usize;
    for (i, c) in (0..spcat::count()).filter_map(|i| spcat::at(i).map(|c| (i, c))) {
        if c.group == g && k < MAX_ITEMS {
            key[k] = (c.pos, 0, i as u8, c.sep_after);
            k += 1;
        }
    }
    for sg in spcat::GROUPS.iter() {
        if sg.parent == g && sg.id != spcat::SPG_ROOT && k < MAX_ITEMS {
            key[k] = (sg.pos, sg.id + 1, 0, sg.sep_after);
            k += 1;
        }
    }
    // 삽입 정렬 (pos 순, 같으면 들어온 차례)
    for i in 1..k {
        let mut j = i;
        while j > 0 && key[j - 1].0 > key[j].0 {
            key.swap(j - 1, j);
            j -= 1;
        }
    }
    let mut n = 0usize;
    for &(_, grp, idx, sep) in &key[..k] {
        if n >= MAX_ITEMS - 1 {
            break;
        }
        if grp > 0 {
            let name = spcat::GROUPS
                .iter()
                .find(|x| x.id == grp - 1)
                .map_or("?", |x| x.name);
            out[n] = Item::Sub(Label::Text(name), Menu::Special(slot, grp - 1));
            n += 1;
        } else if let Some(c) = spcat::at(usize::from(idx)) {
            // 합친 네트워크 카트리지(59)는 화면 이름을 언어에 맞춰 (카탈로그 이름은 영어 한 줄뿐이라 여기서 고름)
            let name = if c.kind == 59 {
                crate::browse_ui::pick("X86 네트워크", "X86 Network", "X86 ネットワーク")
            } else {
                c.name
            };
            out[n] = if c.kind < 0 || c.how == spcat::SPK_NOT_YET {
                Item::Info(Label::Text(name), Info::Blank)
            } else {
                Item::Act(Label::Text(name), Act::SpecialKind(slot, c.kind as u8))
            };
            n += 1;
        }
        if sep && n < MAX_ITEMS - 1 {
            out[n] = Item::Sep;
            n += 1;
        }
    }
    while n > 0 && out[n - 1] == Item::Sep {
        n -= 1;
    }
    n
}

/// 지금 상태 (체크 표시·막은 항목·현재 파일 이름·단축키 글). 기본은 모두 켜져 있고 표시 없음.
/// 레일 상태판 줄 그림
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RailIcon {
    Cart,
    Disk,
    Tape,
    Hard,
    Sound,
}

/// 레일 상태판 한 줄: 그림, 제목·작은 글 길이, 상태(0 비어 있음 · 1 꽂힘 · 2 읽고 쓰는 중), 소리 줄의 계기 칸(0~6)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RailRow {
    pub icon: RailIcon,
    pub tn: usize,
    pub sn: usize,
    pub state: u8,
    pub lvl: u8,
}

pub trait Env {
    /// 이 동작을 고를 수 있나
    fn enabled(&self, _a: Act) -> bool {
        true
    }
    /// 이 하위 메뉴를 열 수 있나 (없는 카트리지 슬롯은 막음)
    fn menu_enabled(&self, _m: Menu) -> bool {
        true
    }
    /// 켜진 토글인가 (줄 앞에 표시)
    fn checked(&self, _a: Act) -> bool {
        false
    }
    /// 현재 상태 줄 글 (`out` 에 쓰고 길이). 0 이면 "(없음)"
    fn info(&self, _i: Info, _out: &mut [u8; 40]) -> usize {
        0
    }
    /// 이 동작에 걸린 단축키 (줄 오른쪽에 보임)
    fn key(&self, _a: Act) -> Option<(u8, u8)> {
        None
    }
    /// 줄 글을 바꿔 보일 때(최근 파일 이름 등) `out` 에 쓰고 길이. 0 이면 표의 글 그대로
    fn act_text(&self, _a: Act, _out: &mut [u8; 40]) -> usize {
        0
    }
    /// 필요한 롬 파일이 없어 흐린 줄인가 (9.0.23 `sp_missing_rom`) — 흐려도 고르면 [`Ev::Missing`] 으로 이유를 알림 (`sp_missing_toast`)
    fn missing(&self, _a: Act) -> bool {
        false
    }
    /// 숨긴 줄인가 (9.0.23 `item_state` −1 → `item_h` 높이 0: 이 기종에 없는 카트리지 칸 3~8, 빈 최근 파일 줄, MIDI 단자가 없을 때의 MIDI 줄 …).
    /// 숨긴 줄은 그리지도 고르지도 않고 자리도 차지하지 않는다 (대조 점검 49번)
    fn hidden(&self, _it: Item) -> bool {
        false
    }
    /// 하위 메뉴 줄 글을 바꿔 보일 때 `out` 에 쓰고 길이 (미디어 메뉴의 카트리지 줄 = 실제 슬롯 번호 "슬롯 1"·"슬롯 2-0", 9.0.23 `item_text` 8.0.173). 0 이면 표의 글
    fn sub_text(&self, _m: Menu, _out: &mut [u8; 40]) -> usize {
        0
    }
    /// 막대 왼쪽 끝 기종 배지 (9.0.23 `draw_bar_badge`): 기종 이름을 `name` 에 쓰고 (세대 0 MSX·1 MSX2·2 MSX2+·3 turbo R, 이름 길이). 모르면 `None` = 배지 없음
    fn bar_machine(&self, _name: &mut [u8; 40]) -> Option<(usize, usize)> {
        None
    }
    /// 레일 아래 상태판의 `i` 번째 줄 (2026-12-06 시안): 제목·작은 글을 `title`·`sub` 에 쓴다. 줄이 더 없으면 `None`
    fn rail_row(&self, _i: usize, _title: &mut [u8; 40], _sub: &mut [u8; 40]) -> Option<RailRow> {
        None
    }
    /// 미디어 메뉴 카트리지 8줄의 차례 (`[i]` = i 번째 줄에 보일 카트리지 자리) — 9.0.23 `cart_slot_order`(실제 슬롯 번호 순서, 없는 슬롯은 뒤). 기본 = 자리 순서
    fn cart_order(&self) -> [u8; 8] {
        [0, 1, 2, 3, 4, 5, 6, 7]
    }
}

/// 카트리지 자리마다 (기본 슬롯, 확장 슬롯 — 없는 자리는 `None`)와 기본 슬롯이 나뉘었는지로 9.0.23 `cart_slot_order` 차례를 셈:
/// 실제 슬롯 번호(기본 × 4 + 확장) 순, 없는 자리는 뒤(자리 순), 같으면 자리 순 (안정 끼워넣기 정렬)
pub fn cart_slot_order(at: &[Option<(usize, usize)>; 8]) -> [u8; 8] {
    let key = |k: usize| at[k].map_or(1000 + k, |(ps, ss)| ps * 4 + ss);
    let mut order = [0u8, 1, 2, 3, 4, 5, 6, 7];
    for i in 1..8 {
        let o = order[i];
        let mut j = i;
        while j > 0 && key(usize::from(order[j - 1])) > key(usize::from(o)) {
            order[j] = order[j - 1];
            j -= 1;
        }
        order[j] = o;
    }
    order
}

/// 9.0.23 `mdp_slot_name` + `item_text`: "슬롯 1"·"슬롯 2-0" (영어·일본어 등은 "Slot1"·"Slot2-0" — 9.0.23 `nt` 는 한국어만 띄어 씀). 없는 자리는 "?"
pub fn slot_label(
    at: Option<(usize, usize)>,
    subslotted: bool,
    lang: u8,
    out: &mut [u8; 40],
) -> usize {
    let head: &[u8] = if lang == 0 {
        "슬롯 ".as_bytes()
    } else {
        b"Slot"
    };
    out[..head.len()].copy_from_slice(head);
    let mut n = head.len();
    match at {
        Some((ps, ss)) if ps <= 3 => {
            out[n] = b'0' + ps as u8;
            n += 1;
            if subslotted {
                out[n] = b'-';
                out[n + 1] = b'0' + (ss & 3) as u8;
                n += 2;
            }
        }
        _ => {
            out[n] = b'?';
            n += 1;
        }
    }
    n
}

/// 줄 글: `Env::act_text` 가 준 글이 있으면 그것, 없으면 표의 글
fn act_label<'b>(lb: Label, a: Act, env: &dyn Env, tb: &'b mut [u8; 40]) -> &'b str {
    let n = env.act_text(a, tb).min(40);
    text_or(lb, tb, n)
}

/// 하위 메뉴 줄 글: `Env::sub_text` 가 준 글이 있으면 그것, 없으면 표의 글
fn sub_label<'b>(lb: Label, m: Menu, env: &dyn Env, tb: &'b mut [u8; 40]) -> &'b str {
    let n = env.sub_text(m, tb).min(40);
    text_or(lb, tb, n)
}

fn text_or(lb: Label, tb: &[u8; 40], n: usize) -> &str {
    if n == 0 {
        return lb.text();
    }
    let mut k = n;
    while k > 0 && core::str::from_utf8(&tb[..k]).is_err() {
        k -= 1;
    }
    core::str::from_utf8(&tb[..k]).unwrap_or("")
}

/// 아무 표시 없는 환경 (시험용)
pub struct NoEnv;
impl Env for NoEnv {}

/// 메뉴가 알리는 일
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    None,
    /// 항목을 골랐다
    Act(Act),
    /// 메뉴 막대를 닫는다
    Close,
    /// 롬 파일이 없어 흐린 줄을 골랐다 ([`Env::missing`]) — 메뉴는 그대로 두고 이유를 알림 (9.0.23 8.7.5 `sp_missing_toast`)
    Missing(Act),
}

/// 사각형
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl Rect {
    pub fn contains(&self, px: i32, py: i32) -> bool {
        px >= self.x as i32
            && py >= self.y as i32
            && px < (self.x + self.w) as i32
            && py < (self.y + self.h) as i32
    }
    /// 두 사각형을 덮는 가장 작은 사각형
    pub fn union(self, o: Rect) -> Rect {
        if self.w == 0 || self.h == 0 {
            return o;
        }
        let (x0, y0) = (self.x.min(o.x), self.y.min(o.y));
        let (x1, y1) = (
            (self.x + self.w).max(o.x + o.w),
            (self.y + self.h).max(o.y + o.h),
        );
        Rect {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }
}

/// 메뉴 막대 상태: 어느 막대 칸이 열렸고, 그 아래 몇 단계가 열려 어느 줄에 있는가
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct MenuBar {
    /// 열린 막대 칸 (0~4)
    pub bar: usize,
    /// 열린 단계 수 − 1 (0 = 막대 칸의 드롭다운만)
    pub depth: usize,
    path: [Menu; MAX_DEPTH],
    /// 단계마다 고른 줄
    pub sel: [usize; MAX_DEPTH],
    /// 드롭다운이 열렸나 (F10 직후에는 막대만 — ←→ 로 칸을 고르고 ↓·Enter 로 열음, 9.0.23 `menu_show`·`menu_key` depth 0)
    pub dropped: bool,
    /// 9.0.23 `mem_bar`·`mem_depth`·`mem_menu`·`mem_sel`: 마지막으로 펼쳐 보인 막대 칸과 단계(열린 단계 수 — 0 = 펼친 적 없음)·줄 ([`MenuBar::remember`])
    mem_bar: usize,
    mem_depth: usize,
    mem_path: [Menu; MAX_DEPTH],
    mem_sel: [usize; MAX_DEPTH],
    /// 9.0.23 `recall_menu`·`recall_sel` (8.0.238): 메뉴마다 마지막에 고른 줄 (`usize::MAX` = 버림)
    recall: [(Menu, usize); RECALL_MAX],
    recall_n: usize,
    /// 미디어 메뉴 카트리지 줄 차례 (9.0.23 `media_menu_reorder` 가 지금 늘어놓은 것)
    media_order: [u8; 8],
    /// 있으면 레일 없이 이 자리에 목록만 띄운다 (슬롯 창의 특수 카트리지). Esc·← 는 첫 단계에서 닫음
    pub at: Option<(u32, u32)>,
}

/// 9.0.23 `MENU_RECALL_MAX`
const RECALL_MAX: usize = 64;
/// 9.0.23 `MENU_REOPEN_DEPTH`: F10 으로 다시 열 때 되살리는 단계 (막대 메뉴 + 그 하위 메뉴 한 단계)
pub const REOPEN_DEPTH: usize = 2;

/// 메뉴가 차지하는 자리들 ([`MenuBar::pieces`])
pub struct Pieces {
    pub rects: [Rect; 8],
    pub n: usize,
    /// 옆에 띄울 창의 왼쪽 위로 바라는 자리
    pub anchor: (u32, u32),
}

/// 줄 높이·막대 높이 등 자리 계산 결과
pub struct Layout {
    pub bar: Rect,
    /// 막대 칸마다 자리
    pub slots: [Rect; 5],
    /// 열린 단계마다 상자
    pub lv: [Rect; MAX_DEPTH],
    /// 열린 단계마다 보이는 줄 범위
    pub win: [Win; MAX_DEPTH],
    /// ▲·▼ 줄 높이
    pub ah: u32,
    /// 막대 칸들이 끝나는 x (로고가 들어갈 자리를 정함)
    pub bar_end: u32,
    /// 기종 배지 (기종 이름을 모르면 없음)
    pub badge: Option<BadgeGeo>,
}

const GAP: u32 = 16;

/// 9.0.23 `ui_rgb` 의 고른 줄·강조(진함)·키 칩·흰색 (나머지는 `status::col`)
const ROWSEL: [u8; 3] = [36, 52, 84];
const ACC2: [u8; 3] = [42, 91, 191];
const CHIP: [u8; 3] = [42, 51, 70];
const WHITE: [u8; 3] = [255, 255, 255];

fn rgb(c: [u8; 3]) -> u32 {
    (u32::from(c[0]) << 16) | (u32::from(c[1]) << 8) | u32::from(c[2])
}

/// 메뉴 막대 높이 (9.0.23 `bar_h`: 글 한 줄 + 10 점 + 배지 밑 기종 이름 자리)
pub fn bar_h(f: &Font, sc: u32) -> u32 {
    f.height * sc + 10 * sc + f.height
}

/// 기종 이름에서 배지와 겹치는 "MSX - " 앞부분을 뺌 (9.0.23 `mach_short_name`)
pub fn short_name(n: &str) -> &str {
    let b = n.as_bytes();
    if b.len() >= 3
        && b[..3].eq_ignore_ascii_case(b"msx")
        && let Some(p) = n.find(" - ")
    {
        return &n[p + 3..];
    }
    n
}

/// 막대 왼쪽 끝 기종 배지 자리 (9.0.23 `bar_badge_w`·`draw_bar_badge`)
#[derive(Clone, Copy)]
pub struct BadgeGeo {
    era: usize,
    /// 배지 그림 폭, 높이(막대 높이에서 정함)
    bw: u32,
    th: u32,
    /// 카드 밖 여백까지 합친 폭
    total: u32,
    name: [u8; 40],
    nlen: usize,
}

fn badge_geo(f: &Font, sc: u32, env: &dyn Env) -> Option<BadgeGeo> {
    let mut name = [0u8; 40];
    let (era, nlen) = env.bar_machine(&mut name)?;
    let th = bar_h(f, sc) - 4 * sc - f.height - 7 * sc;
    let (bw, _) = status::badge_fit(era, 200 * sc, th)?;
    let nm = core::str::from_utf8(&name[..nlen]).unwrap_or("");
    let nw = (f.text_width(nm)).min(150 * sc);
    let iw = 12 * sc + 6 * sc + bw;
    Some(BadgeGeo {
        era,
        bw,
        th,
        total: 8 * sc + iw.max(nw) + 8 * sc + 8 * sc,
        name,
        nlen,
    })
}

fn draw_bar_badge(c: &mut Canvas<'_>, f: &Font, sc: u32, b: &BadgeGeo, bh: u32) {
    let (x, y, h, cw) = (8 * sc, 2 * sc, bh - 4 * sc, b.total - 8 * sc);
    status::rframe(c, x, y, cw, h, 6 * sc, col::LINE, col::CARD, sc);
    let band = [col::BAD, col::WARN, col::OK, col::ACC];
    let iw = 12 * sc + 6 * sc + b.bw;
    let (bx, by) = (x + (cw - iw) / 2, y + 3 * sc);
    for (i, bc) in band.iter().enumerate() {
        status::rrect(c, bx + i as u32 * 3 * sc, by, 2 * sc, b.th, sc, *bc);
    }
    status::draw_badge(c, bx + 12 * sc + 6 * sc, by, b.bw, b.th, b.era);
    let nm = crate::overlay::fit(
        f,
        core::str::from_utf8(&b.name[..b.nlen]).unwrap_or(""),
        150 * sc,
    );
    let nw = f.text_width(nm);
    c.text_s(
        f,
        x + (cw - nw) / 2,
        by + b.th + sc,
        nm,
        rgb(col::TEXT),
        None,
        1,
    );
}

/// 막대 오른쪽 X86MSX 로고 (9.0.23 `draw_bar` 3.0.11: 둥근 타일 안 MSX 네 색 줄 + "X86"(강조색)"MSX"(흰색, 두껍게) + 버전)
fn draw_logo(c: &mut Canvas<'_>, f: &Font, sc: u32, bh: u32, bar_end: u32) {
    let lh = f.height * sc;
    let (th, ty) = (bh - 10 * sc, 5 * sc);
    let tw = |s: &str| f.text_width(s) * sc;
    let ver = crate::aboutwin::VERSION;
    let (ww, vw) = (tw("X86") + tw("MSX") + sc, tw(ver));
    let tot = th + 10 * sc + ww + 8 * sc + vw;
    let right = c.w.saturating_sub(12 * sc);
    let lx = right.saturating_sub(tot);
    if lx <= bar_end + 16 * sc {
        return;
    }
    status::rframe(c, lx, ty, th, th, th / 4, col::LINE, col::CARD, sc);
    let band = [col::BAD, col::WARN, col::OK, col::ACC];
    let bw = (th / 7).max(1);
    let gap = (th - 4 * bw) / 5;
    let bhh = th * 3 / 5;
    let by = ty + (th - bhh) / 2;
    for (i, bc) in band.iter().enumerate() {
        status::rrect(
            c,
            lx + gap + i as u32 * (bw + gap),
            by,
            bw,
            bhh,
            bw / 2,
            *bc,
        );
    }
    let (tx, yy) = (lx + th + 10 * sc, (bh - lh) / 2);
    for b in 0..2 {
        c.text_s(f, tx + b * sc, yy, "X86", rgb(col::ACC), None, sc);
    }
    let mx = tx + tw("X86") + sc;
    for b in 0..2 {
        c.text_s(f, mx + b * sc, yy, "MSX", rgb(col::TEXT), None, sc);
    }
    c.text_s(
        f,
        mx + tw("MSX") + 8 * sc + sc,
        (bh - lh) / 2,
        ver,
        rgb(col::MUTED),
        None,
        sc,
    );
}

/// 줄 높이 (9.0.23 `item_h`: 숨긴 줄 0, 구분선 11 점, 나머지 글 한 줄 + 12 점)
fn item_h(it: &Item, f: &Font, sc: u32, env: &dyn Env) -> u32 {
    if env.hidden(*it) {
        0
    } else if matches!(it, Item::Sep) {
        11 * sc
    } else {
        f.height * sc + 12 * sc
    }
}

/// 줄 앞 그림 (9.0.23 `draw_dropdown`·`media_item_icon`: 속성 창 줄, 슬롯·디스크·하드·카세트)
fn item_icon(it: &Item) -> Option<usize> {
    use crate::status::ic;
    match it {
        Item::Act(_, Act::PropsMix | Act::LineMix) => Some(ic::MIXER),
        Item::Act(_, Act::PropsKb) => Some(ic::KEYBOARD),
        Item::Act(_, Act::PropsEmu) => Some(ic::GEAR),
        Item::Sub(_, Menu::Cart(_)) => Some(ic::CART),
        Item::Sub(_, Menu::Disk(_)) => Some(ic::FDD),
        Item::Sub(_, Menu::Hard) => Some(ic::HD),
        Item::Sub(_, Menu::Tape) => Some(ic::CAS),
        _ => None,
    }
}

/// 열린 단계 하나의 보이는 줄 범위 (`first..last`), 그 단계 상자 위에서 고른 줄 위쪽까지의 거리(`off`, 하위 메뉴 자리 맞춤)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Win {
    pub first: usize,
    pub last: usize,
    pub off: u32,
}

fn selectable(it: &Item, env: &dyn Env) -> bool {
    if env.hidden(*it) {
        return false;
    }
    match it {
        Item::Act(_, a) => env.enabled(*a),
        Item::Sub(_, m) => env.menu_enabled(*m),
        Item::Info(..) | Item::Sep => false,
    }
}

impl Default for MenuBar {
    fn default() -> Self {
        Self::new()
    }
}

impl MenuBar {
    pub const fn new() -> Self {
        Self {
            bar: 0,
            depth: 0,
            path: [Menu::File; MAX_DEPTH],
            sel: [0; MAX_DEPTH],
            dropped: false,
            mem_bar: 0,
            mem_depth: 0,
            mem_path: [Menu::File; MAX_DEPTH],
            mem_sel: [0; MAX_DEPTH],
            recall: [(Menu::File, 0); RECALL_MAX],
            recall_n: 0,
            media_order: [0, 1, 2, 3, 4, 5, 6, 7],
            at: None,
        }
    }

    /// 메뉴 `m` 의 줄. 미디어 메뉴의 카트리지 8줄(표 [`items`] 는 9.0.23 그대로 — 단축키 이름이 여기서 나옴)은 화면에서 "카트리지" 한 줄(슬롯 창),
    /// 디스크 A·B 두 줄은 "디스크" 한 줄(디스크 창)
    fn items_of(&self, m: Menu, out: &mut [Item; MAX_ITEMS]) -> usize {
        let n = items(m, out);
        if m != Menu::Media {
            return n;
        }
        out[0] = a_slots();
        out.copy_within(8..n, 1);
        let n = n - 7;
        // [카트리지, 구분선, 디스크 A, 디스크 B, 하드, …] → [카트리지, 구분선, 디스크, 하드, …]
        out[2] = a_disks();
        out.copy_within(4..n, 3);
        out[3] = a_hard(); // 하드 디스크 줄은 부메뉴가 아니라 하드 디스크 창
        let n = n - 1;
        if let Some(i) = out[..n]
            .iter()
            .position(|it| matches!(it, Item::Sub(_, Menu::Tape)))
        {
            out[i] = a_tape(); // 카세트 줄도 부메뉴가 아니라 카세트 창
        }
        n
    }

    /// 지금 화면에 펼쳐진 메뉴들 (드롭다운이 없으면 빈 조각) — 껍데기가 그릴 줄의 상태(롬 파일 있음 등)를 미리 재는 데 씀
    pub fn open_menus(&self) -> &[Menu] {
        if self.dropped {
            &self.path[..=self.depth]
        } else {
            &[]
        }
    }

    fn recall_store(&mut self, m: Menu, sel: usize) {
        if let Some(r) = self.recall[..self.recall_n].iter_mut().find(|r| r.0 == m) {
            r.1 = sel;
        } else if self.recall_n < RECALL_MAX {
            self.recall[self.recall_n] = (m, sel);
            self.recall_n += 1;
        }
    }

    fn recall_find(&self, m: Menu) -> Option<usize> {
        self.recall[..self.recall_n]
            .iter()
            .find(|r| r.0 == m)
            .map(|r| r.1)
            .filter(|&s| s != usize::MAX)
    }

    /// 9.0.23 `open_level`: 메뉴 `m` 을 한 단계 더 펼치고, 흐리지 않은 첫 줄 — 이 메뉴에서 마지막에 고른 줄이 있고 고를 수 있으면 그 줄 — 에 초점
    fn open_level(&mut self, m: Menu, env: &dyn Env) {
        let lv = if self.dropped { self.depth + 1 } else { 0 };
        if lv >= MAX_DEPTH {
            return;
        }
        self.path[lv] = m;
        self.depth = lv;
        self.dropped = true;
        self.sel[lv] = self.first(lv, env);
        if let Some(r) = self.recall_find(m) {
            let mut it = [Item::Sep; MAX_ITEMS];
            let n = self.items_of(m, &mut it);
            if r < n && selectable(&it[r], env) {
                self.sel[lv] = r;
            }
        }
    }

    /// 열기: `bar` 칸의 드롭다운을 연다
    pub fn open(&mut self, bar: usize, env: &dyn Env) {
        self.bar = bar % BAR.len();
        self.depth = 0;
        self.dropped = false;
        self.open_level(BAR[self.bar], env);
    }

    /// "파일" 칸부터 `path` 의 아래 메뉴를 차례로 펼친다 (9.0.23 `menu_open_path` — 미디어·테이프 위치 단축키). 줄을 못 찾는 곳에서 멈춤
    pub fn open_path(&mut self, path: &[Menu], env: &dyn Env) {
        self.open(0, env);
        for &m in path {
            let mut it = [Item::Sep; MAX_ITEMS];
            let n = self.items_of(self.path[self.depth], &mut it);
            let Some(i) = (0..n).find(|&i| matches!(it[i], Item::Sub(_, s) if s == m)) else {
                // 카세트 부메뉴는 미디어 메뉴에 줄이 없다(카세트 창) — 테이프 위치 단축키만 이 길로 직접 펼침
                if m == Menu::Tape {
                    self.open_level(m, env);
                    continue;
                }
                return;
            };
            self.sel[self.depth] = i;
            self.open_level(m, env);
        }
    }

    /// "파일" 칸 옆에 메뉴 `m` 하나만 펼친다 (슬롯 창의 특수 카트리지·최근 파일)
    pub fn open_only(&mut self, m: Menu, env: &dyn Env) {
        self.bar = 0;
        self.depth = 0;
        self.dropped = false;
        self.open_level(m, env);
    }

    /// 막대만 띄우고 `bar` 칸에 초점 (드롭다운은 ↓·Enter 로)
    pub fn open_bar(&mut self, bar: usize) {
        self.bar = bar % BAR.len();
        self.depth = 0;
        self.dropped = false;
    }

    /// F10 (9.0.23 `menu_show`): 미디어 메뉴의 카트리지 줄 차례를 맞추고(바뀌면 그 메뉴의 기억한 줄은 버림), 직전에 펼쳐 둔 막대 칸과
    /// [`REOPEN_DEPTH`] 단계까지의 메뉴·고른 줄을 되살린다 (처음엔 "파일" 칸, 막대만)
    pub fn show(&mut self, env: &dyn Env) {
        let order = env.cart_order();
        if order != self.media_order {
            self.media_order = order;
            self.recall_store(Menu::Media, usize::MAX);
            if self.mem_depth > 1 && self.mem_path[1] == Menu::Media {
                self.mem_depth = 1;
            }
        }
        self.bar = if self.mem_bar < BAR.len() {
            self.mem_bar
        } else {
            0
        };
        self.depth = 0;
        self.dropped = false;
        for k in 0..self.mem_depth.min(REOPEN_DEPTH) {
            self.open_level(self.mem_path[k], env);
            let mut it = [Item::Sep; MAX_ITEMS];
            let n = self.items_of(self.mem_path[k], &mut it);
            if self.mem_sel[k] < n {
                self.sel[self.depth] = self.mem_sel[k];
            }
        }
    }

    /// 지금 펼친 상태를 기억 (9.0.23 `draw_menus` 4.0.134: 펼친 단계가 있을 때 그릴 때마다) — 다음 [`MenuBar::show`] 와 메뉴마다 마지막 줄([`MenuBar::open_level`])이 씀
    pub fn remember(&mut self) {
        if !self.dropped {
            return;
        }
        self.mem_bar = self.bar;
        self.mem_depth = self.depth + 1;
        for k in 0..=self.depth {
            self.mem_path[k] = self.path[k];
            self.mem_sel[k] = self.sel[k];
            self.recall_store(self.path[k], self.sel[k]);
        }
    }

    /// 열린 단계 `lv` 의 메뉴
    pub fn menu_at(&self, lv: usize) -> Menu {
        self.path[lv.min(MAX_DEPTH - 1)]
    }

    fn first(&self, lv: usize, env: &dyn Env) -> usize {
        let mut it = [Item::Sep; MAX_ITEMS];
        let n = self.items_of(self.path[lv], &mut it);
        (0..n).find(|&i| selectable(&it[i], env)).unwrap_or(0)
    }

    fn step(&mut self, dir: isize, env: &dyn Env) {
        let mut it = [Item::Sep; MAX_ITEMS];
        let lv = self.depth;
        let n = self.items_of(self.path[lv], &mut it);
        if n == 0 {
            return;
        }
        let mut s = self.sel[lv];
        for _ in 0..n {
            s = (s as isize + dir).rem_euclid(n as isize) as usize;
            if selectable(&it[s], env) {
                self.sel[lv] = s;
                return;
            }
        }
    }

    fn enter(&mut self, env: &dyn Env) -> Ev {
        let mut it = [Item::Sep; MAX_ITEMS];
        let lv = self.depth;
        let n = self.items_of(self.path[lv], &mut it);
        let s = self.sel[lv];
        if s >= n || env.hidden(it[s]) {
            return Ev::None;
        }
        match it[s] {
            Item::Act(_, a) if !env.enabled(a) && env.missing(a) => Ev::Missing(a), // 9.0.23 menu_key Enter: 롬이 없어 흐린 줄 → 이유 알림
            Item::Act(_, a) if env.enabled(a) => Ev::Act(a),
            Item::Sub(_, m) if env.menu_enabled(m) && lv + 1 < MAX_DEPTH => {
                self.open_level(m, env);
                Ev::None
            }
            _ => Ev::None,
        }
    }

    fn is_sub_selected(&self) -> bool {
        let mut it = [Item::Sep; MAX_ITEMS];
        let n = self.items_of(self.path[self.depth], &mut it);
        self.sel[self.depth] < n && matches!(it[self.sel[self.depth]], Item::Sub(..))
    }

    /// 키 하나 (9.0.23 `menu_key`)
    pub fn key(&mut self, k: Key, env: &dyn Env) -> Ev {
        if self.at.is_some() {
            match k {
                _ if !self.dropped => return Ev::Close,
                Key::Esc | Key::Left if self.depth == 0 => return Ev::Close,
                Key::Right if !self.is_sub_selected() => return Ev::None,
                _ => {}
            }
        }
        if !self.dropped {
            // 막대에 초점: ←→ 칸 고르기, ↓·Enter 드롭다운 열기, Esc 닫기 (9.0.23 `menu_key` depth 0)
            // 왼쪽 세로 레일(새 모양): ↑↓ 칸 고르기, →·Enter 열기
            let k = match k {
                _ if !rail::on() => k,
                Key::Up => Key::Left,
                Key::Down => Key::Right,
                Key::Right => Key::Enter,
                Key::Left => return Ev::None,
                _ => k,
            };
            match k {
                Key::Left => self.open_bar(self.bar + BAR.len() - 1),
                Key::Right => self.open_bar(self.bar + 1),
                Key::Down | Key::Enter => self.open(self.bar, env),
                Key::Esc => return Ev::Close,
                _ => {}
            }
            return Ev::None;
        }
        match k {
            Key::Up => self.step(-1, env),
            Key::Down => self.step(1, env),
            Key::Enter => return self.enter(env),
            Key::Right => {
                if self.is_sub_selected() {
                    return self.enter(env);
                }
                // 왼쪽 레일에서는 → 로 옆 메뉴로 넘어가지 않는다 (막대 모양만 9.0.23 처럼 다음 메뉴)
                if !rail::on() {
                    self.open(self.bar + 1, env);
                }
            }
            Key::Left => {
                if self.depth > 0 {
                    self.depth -= 1;
                } else if rail::on() {
                    self.dropped = false; // 부메뉴를 닫고 대메뉴(레일)로
                } else {
                    self.open(self.bar + BAR.len() - 1, env);
                }
            }
            Key::Esc => {
                if self.depth > 0 {
                    self.depth -= 1;
                } else {
                    self.dropped = false; // 드롭다운을 닫고 막대 초점으로 (한 번 더 Esc 면 닫음)
                }
            }
            Key::PanLeft
            | Key::PanRight
            | Key::PanCenter
            | Key::Space
            | Key::Tab
            | Key::Num(_)
            | Key::PageUp
            | Key::PageDown
            | Key::Auto
            | Key::Insert
            | Key::Home
            | Key::Delete => {}
        }
        Ev::None
    }

    /// 자리 계산 (9.0.23 `bar_x`·`layout_menu`·`draw_dropdown` 의 자리·쪽 넘김): 막대는 맨 위 전체 폭(왼쪽 끝 기종 배지, 칸마다 글 + 28 점), 드롭다운은 막대 칸 밑 2 점,
    /// 하위 메뉴는 부모 상자 오른쪽(겹침 6 점)·부모 줄 높이에 맞춤, 화면보다 길면 고른 줄이 보이게 밀어 ▲·▼ 를 둔다. `sc` = 배율, `cw`·`ch` = 화면 크기
    pub fn layout(&self, f: &Font, sc: u32, cw: u32, ch: u32, env: &dyn Env) -> Layout {
        if rail::on() {
            return rail::layout(self, cw, ch, env);
        }
        let lh = f.height * sc;
        let bh = bar_h(f, sc);
        let badge = badge_geo(f, sc, env);
        let mut slots = [Rect::default(); 5];
        let mut x = 18 * sc + badge.map_or(0, |b| b.total);
        for (i, s) in slots.iter_mut().enumerate() {
            let t = f.text_width(bar_label(i)) * sc;
            *s = Rect {
                x: x.saturating_sub(10 * sc),
                y: 0,
                w: t + 20 * sc,
                h: bh,
            };
            x += t + 28 * sc;
        }
        let ah = lh + 4 * sc;
        let avail = ch.saturating_sub(4 * sc);
        let mut lv = [Rect::default(); MAX_DEPTH];
        let mut win = [Win::default(); MAX_DEPTH];
        let mut items_buf = [Item::Sep; MAX_ITEMS];
        for l in 0..=self.depth {
            if !self.dropped {
                break;
            }
            let n = self.items_of(self.path[l], &mut items_buf);
            let it = &items_buf[..n];
            let (mut lw, mut kw) = (0u32, 0u32);
            let mut buf = [0u8; 40];
            let mut tb = [0u8; 40];
            for item in it.iter().filter(|x| !env.hidden(**x)) {
                let (lab, extra, key) = match item {
                    Item::Act(lb, a) => {
                        let key = env.key(*a).map_or(0, |(v, m)| {
                            let mut kb = [0u8; 40];
                            let kn = crate::shortcuts::combo_name(v, m, &mut kb);
                            f.text_width(core::str::from_utf8(&kb[..kn]).unwrap_or("")) * sc
                                + 12 * sc
                        });
                        (act_label(*lb, *a, env, &mut tb), 0, key)
                    }
                    Item::Sub(lb, m) => (sub_label(*lb, *m, env, &mut tb), 0, 0),
                    Item::Info(lb, Info::Blank) => (lb.text(), 0, 0),
                    Item::Info(lb, i) => {
                        let k = env.info(*i, &mut buf);
                        (
                            lb.text(),
                            GAP * sc
                                + (f.text_width(core::str::from_utf8(&buf[..k]).unwrap_or(""))
                                    .max(f.text_width("-")))
                                    * sc,
                            0,
                        )
                    }
                    Item::Sep => continue,
                };
                lw = lw.max((f.text_width(lab) * sc + extra).min(cw / 2));
                kw = kw.max(key);
            }
            let w =
                (lh + 14 * sc + lw + if kw > 0 { kw + 32 * sc } else { 0 } + lh + 20 * sc).min(cw);
            let hs = |i: usize| item_h(&it[i], f, sc, env);
            let total = 12 * sc + (0..n).map(hs).sum::<u32>();
            let sel = self.sel[l].min(n.saturating_sub(1));
            let (mut first, mut last, mut h, mut scrolled) = (0usize, n, total, false);
            if total > avail {
                scrolled = true;
                while first < sel {
                    let t = 12 * sc
                        + if first > 0 { ah } else { 0 }
                        + ah
                        + (first..=sel).map(hs).sum::<u32>();
                    if t <= avail {
                        break;
                    }
                    first += 1;
                }
                let mut t = 12 * sc + if first > 0 { ah } else { 0 };
                last = first;
                while last < n {
                    let need = hs(last) + if last < n - 1 { ah } else { 0 };
                    if t + need > avail {
                        break;
                    }
                    t += hs(last);
                    last += 1;
                }
                h = t + if last < n { ah } else { 0 };
            }
            let (mut px, mut py);
            if l == 0 {
                px = slots[self.bar].x;
                py = bh + 2 * sc;
            } else {
                let par = lv[l - 1];
                px = par.x + par.w - 6 * sc;
                py = par.y + win[l - 1].off;
            }
            if scrolled {
                py = 2 * sc;
            }
            if py + h > ch {
                py = ch.saturating_sub(h);
            }
            if px + w > cw {
                px = cw.saturating_sub(w);
            }
            let off = if first > 0 { ah } else { 0 } + (first..sel).map(hs).sum::<u32>();
            lv[l] = Rect { x: px, y: py, w, h };
            win[l] = Win { first, last, off };
        }
        Layout {
            bar: Rect {
                x: 0,
                y: 0,
                w: cw,
                h: bh,
            },
            slots,
            lv,
            win,
            ah,
            bar_end: x,
            badge,
        }
    }

    /// 메뉴가 화면에 차지하는 자리들(막대·레일·기종판·열린 칸마다, 그림자 포함)과 창을 띄울 자리 `anchor`(마지막으로 열린 칸의 오른쪽 옆, 칸 맨 위)
    pub fn pieces(&self, f: &Font, sc: u32, cw: u32, ch: u32, env: &dyn Env) -> Pieces {
        let lay = self.layout(f, sc, cw, ch, env);
        let mut out = Pieces {
            rects: [Rect::default(); 8],
            n: 0,
            anchor: (0, 0),
        };
        let mut push = |r: Rect| {
            if r.w > 0 && r.h > 0 && out.n < 8 {
                out.rects[out.n] = Rect {
                    x: r.x.min(cw),
                    y: r.y.min(ch),
                    w: r.w.min(cw.saturating_sub(r.x)),
                    h: r.h.min(ch.saturating_sub(r.y)),
                };
                out.n += 1;
            }
        };
        let gap = ch * 10 / 800;
        let mut last = lay.bar;
        if rail::on() {
            if let Some(r) = rail::rail_rect(self, cw, ch, env) {
                push(r);
            }
            if let Some(r) = rail::machine_rect(cw, ch, env) {
                push(r);
            }
            for r in lay
                .lv
                .iter()
                .take(self.depth.min(MAX_DEPTH - 1) + 1)
                .filter(|_| self.dropped)
            {
                push(rail::box_rect(*r, cw, ch));
                last = *r;
            }
        } else {
            push(Rect {
                x: 0,
                y: 0,
                w: cw,
                h: lay.bar.h + 8 * sc,
            });
            for r in lay
                .lv
                .iter()
                .take(self.depth.min(MAX_DEPTH - 1) + 1)
                .filter(|_| self.dropped)
            {
                push(Rect {
                    x: r.x,
                    y: r.y,
                    w: r.w + 8 * sc,
                    h: r.h + 8 * sc,
                });
                last = *r;
            }
        }
        out.anchor = (last.x + last.w + gap, last.y);
        out
    }

    /// 그린다. 돌려줌 = 그린 곳(그림자 포함)을 덮는 사각형(그 부분만 화면에 올리면 됨)
    pub fn draw(&self, c: &mut Canvas<'_>, f: &Font, sc: u32, env: &dyn Env) -> Rect {
        if rail::on() {
            return rail::draw(self, c, env);
        }
        let lay = self.layout(f, sc, c.w, c.h, env);
        let (bh, lh) = (lay.bar.h, f.height * sc);
        // 막대 (9.0.23 `draw_bar`)
        c.fill_rect(0, 0, c.w, bh, rgb(col::HEAD));
        c.fill_rect(0, bh - sc, c.w, sc, rgb(col::LINE));
        if let Some(b) = &lay.badge {
            draw_bar_badge(c, f, sc, b, bh);
        }
        for (i, s) in lay.slots.iter().enumerate() {
            let x = s.x + 10 * sc;
            let on = i == self.bar;
            if on {
                status::rrect(
                    c,
                    s.x,
                    3 * sc,
                    s.w,
                    bh - 6 * sc,
                    5 * sc,
                    if self.dropped { ROWSEL } else { ACC2 },
                );
                c.fill_rect(
                    x - 4 * sc,
                    bh - 3 * sc,
                    s.w - 12 * sc,
                    2 * sc,
                    rgb(col::ACC),
                );
            }
            c.text_s(
                f,
                x,
                (bh - lh) / 2,
                bar_label(i),
                rgb(if on { WHITE } else { col::TEXT }),
                None,
                sc,
            );
        }
        draw_logo(c, f, sc, bh, lay.bar_end);
        let mut cover = lay.bar;
        let mut it = [Item::Sep; MAX_ITEMS];
        for l in 0..=self.depth {
            if !self.dropped {
                break;
            }
            let r = lay.lv[l];
            let wn = lay.win[l];
            let n = self.items_of(self.path[l], &mut it);
            let active = l == self.depth;
            // 그림자(오른쪽 아래로 4·6 점)와 둥근 틀
            status::rrect(c, r.x + 4 * sc, r.y + 6 * sc, r.w, r.h, 8 * sc, col::SHADOW);
            status::rframe(c, r.x, r.y, r.w, r.h, 8 * sc, col::LINE, col::CARD, sc);
            let mut iy = r.y + 6 * sc;
            if wn.first > 0 {
                c.text_s(
                    f,
                    r.x + (r.w - f.text_width("▲") * sc) / 2,
                    iy + (lay.ah - lh) / 2,
                    "▲",
                    rgb(col::MUTED),
                    None,
                    sc,
                );
                iy += lay.ah;
            }
            let mut buf = [0u8; 40];
            for (i, item) in it[..n].iter().enumerate().take(wn.last).skip(wn.first) {
                let ih = item_h(item, f, sc, env);
                if ih == 0 {
                    continue;
                }
                if matches!(item, Item::Sep) {
                    c.fill_rect(
                        r.x + 12 * sc,
                        iy + ih / 2,
                        r.w - 24 * sc,
                        sc,
                        rgb(col::LINE),
                    );
                    iy += ih;
                    continue;
                }
                let on = i == self.sel[l] && selectable(item, env);
                let enabled = match item {
                    Item::Act(_, a) => env.enabled(*a),
                    Item::Sub(_, m) => env.menu_enabled(*m),
                    _ => true,
                };
                let fg = if on {
                    WHITE
                } else if !enabled {
                    col::FAINT
                } else if matches!(item, Item::Info(..)) {
                    col::MUTED
                } else {
                    col::TEXT
                };
                let rowbg = if on {
                    if active { ACC2 } else { ROWSEL }
                } else {
                    col::CARD
                };
                if on {
                    status::rrect(c, r.x + 6 * sc, iy, r.w - 12 * sc, ih, 5 * sc, rowbg);
                    if active {
                        status::rrect(
                            c,
                            r.x + 6 * sc,
                            iy + 4 * sc,
                            3 * sc,
                            ih - 8 * sc,
                            sc,
                            col::ACC,
                        );
                    }
                }
                let ty = iy + (ih - lh) / 2;
                let checked = matches!(item, Item::Act(_, a) if env.checked(*a));
                if checked {
                    let d0 = lh / 3;
                    status::rrect(
                        c,
                        r.x + 14 * sc + (lh - d0) / 2,
                        iy + (ih - d0) / 2,
                        d0,
                        d0,
                        d0 / 2,
                        if on { WHITE } else { col::OK },
                    );
                } else if let Some(ic) = item_icon(item) {
                    status::draw_icon(
                        c,
                        r.x + 12 * sc,
                        iy + (ih - lh) / 2,
                        lh,
                        ic,
                        fg,
                        if on { WHITE } else { col::ACC },
                        rowbg,
                    );
                }
                let tx = r.x + lh + 18 * sc;
                let maxw = r.w.saturating_sub(lh + 30 * sc);
                let mut tb = [0u8; 40];
                match *item {
                    Item::Act(lb, a) => {
                        let lab = act_label(lb, a, env, &mut tb);
                        c.text_s(
                            f,
                            tx,
                            ty,
                            crate::overlay::fit(f, lab, maxw / sc),
                            rgb(fg),
                            None,
                            sc,
                        );
                        if let Some((v, m)) = env.key(a) {
                            let mut kb = [0u8; 40];
                            let kn = crate::shortcuts::combo_name(v, m, &mut kb);
                            let ks = core::str::from_utf8(&kb[..kn]).unwrap_or("");
                            let sw = f.text_width(ks) * sc;
                            if enabled {
                                // 키 칩: 둥근 상자 안 작은 글자 (9.0.23 `ui_keychip`)
                                let (chh, kw) = (lh + 6 * sc, sw + 12 * sc);
                                let cx = r.x + r.w - kw - 16 * sc;
                                let cy = iy + (ih - chh) / 2;
                                status::rrect(c, cx, cy, kw, chh, 3 * sc, CHIP);
                                c.text_s(
                                    f,
                                    cx + 6 * sc,
                                    cy + (chh - lh) / 2,
                                    ks,
                                    rgb(col::TEXT),
                                    None,
                                    sc,
                                );
                            } else {
                                c.text_s(
                                    f,
                                    r.x + r.w - sw - 22 * sc,
                                    ty,
                                    ks,
                                    rgb(col::FAINT),
                                    None,
                                    sc,
                                );
                            }
                        }
                    }
                    Item::Sub(lb, m) => {
                        let lab = sub_label(lb, m, env, &mut tb);
                        c.text_s(
                            f,
                            tx,
                            ty,
                            crate::overlay::fit(f, lab, maxw / sc),
                            rgb(fg),
                            None,
                            sc,
                        );
                        c.text_s(
                            f,
                            r.x + r.w - lh - 4 * sc,
                            ty,
                            "▶",
                            rgb(if on { WHITE } else { col::MUTED }),
                            None,
                            sc,
                        );
                    }
                    Item::Info(lb, Info::Blank) => {
                        c.text_s(f, tx, ty, lb.text(), rgb(col::FAINT), None, sc);
                    }
                    Item::Info(lb, inf) => {
                        let k = env.info(inf, &mut buf);
                        let v = if k == 0 {
                            "-"
                        } else {
                            core::str::from_utf8(&buf[..k]).unwrap_or("?")
                        };
                        c.text_s(f, tx, ty, lb.text(), rgb(col::MUTED), None, sc);
                        let vw = f.text_width(v) * sc;
                        c.text_s(f, r.x + r.w - vw - 22 * sc, ty, v, rgb(col::TEXT), None, sc);
                    }
                    Item::Sep => {}
                }
                iy += ih;
            }
            if wn.last < n {
                c.text_s(
                    f,
                    r.x + (r.w - f.text_width("▼") * sc) / 2,
                    iy + (lay.ah - lh) / 2,
                    "▼",
                    rgb(col::MUTED),
                    None,
                    sc,
                );
            }
            cover = cover.union(Rect {
                x: r.x,
                y: r.y,
                w: r.w + 4 * sc,
                h: r.h + 6 * sc,
            });
        }
        cover
    }

    /// 마우스 한 번 (9.0.23 `menu_mouse` 와 같은 뜻). `(x, y)` = 포인터, `press` = 이번에 새로 눌린 단추 비트(1 왼쪽, 2 오른쪽), `wheel` = 휠(양수 = 아래).
    /// 가리키면 그 줄을 고르고, 왼쪽 단추는 고르기·열기, 오른쪽 단추는 Esc(막대만 떠 있을 때는 아무 일 없음 — 9.0.23 3.8.1), 메뉴 밖의 왼쪽 단추는 닫기.
    /// 휠은 포인터 자리와 상관없이 ↑/↓ 키를 `|wheel|` 번 (15 까지 — 9.0.23 `menu_mouse`: 한 칸 = `MouseWheel` 줄, 부르는 쪽이 곱해서 넘김)
    #[allow(clippy::too_many_arguments)]
    pub fn mouse(
        &mut self,
        x: i32,
        y: i32,
        press: u8,
        wheel: i32,
        f: &Font,
        sc: u32,
        cw: u32,
        ch: u32,
        env: &dyn Env,
    ) -> Ev {
        let ev = self.mouse_at(x, y, press, f, sc, cw, ch, env);
        if ev != Ev::None || wheel == 0 {
            return ev;
        }
        let k = if wheel > 0 { Key::Down } else { Key::Up };
        for _ in 0..wheel.unsigned_abs().min(15) {
            let e = self.key(k, env);
            if e != Ev::None {
                return e;
            }
        }
        Ev::None
    }

    #[allow(clippy::too_many_arguments)]
    fn mouse_at(
        &mut self,
        x: i32,
        y: i32,
        press: u8,
        f: &Font,
        sc: u32,
        cw: u32,
        ch: u32,
        env: &dyn Env,
    ) -> Ev {
        let lay = self.layout(f, sc, cw, ch, env);
        // 막대 칸 위: 가리키면 그 칸에 초점(드롭다운이 열려 있으면 그 메뉴로), 왼쪽 단추로 열기
        if lay.bar.contains(x, y) {
            if let Some(i) = lay.slots.iter().position(|s| s.contains(x, y)) {
                if !self.dropped {
                    self.bar = i;
                    if press & 1 != 0 {
                        self.open(i, env);
                    }
                } else if i != self.bar || (press & 1 != 0 && self.depth > 0) {
                    self.open(i, env);
                }
            }
            // 오른쪽 단추 = 닫기: 펼친 단계가 있으면 한 단계 뒤로(Esc), 막대만 떠 있으면 메뉴를 닫음
            if press & 2 != 0 {
                return if self.dropped {
                    self.key(Key::Esc, env)
                } else {
                    Ev::Close
                };
            }
            return Ev::None;
        }
        if !self.dropped {
            return if press & 3 != 0 { Ev::Close } else { Ev::None };
        }
        // 안쪽 단계부터 (위에 겹친 상자가 먼저)
        let mut hit = None;
        for l in (0..=self.depth).rev() {
            if lay.lv[l].contains(x, y) {
                hit = Some(l);
                break;
            }
        }
        let Some(l) = hit else {
            if press & 1 != 0 {
                return Ev::Close;
            }
            if press & 2 != 0 {
                return self.key(Key::Esc, env);
            }
            return Ev::None;
        };
        let mut it = [Item::Sep; MAX_ITEMS];
        let n = self.items_of(self.path[l], &mut it);
        // 상자 안의 줄 찾기 (9.0.23 `draw_dropdown` 이 건 칸: 줄마다 높이가 다르고 ▲·▼ 줄이 있음)
        let (r, wn) = (lay.lv[l], lay.win[l]);
        let mut iy = r.y
            + if rail::on() {
                rail::pad(cw, ch) + rail::head(self, l, cw, ch)
            } else {
                6 * sc
            };
        let mut arrow = 0i32;
        let mut row = MAX_ITEMS;
        if wn.first > 0 {
            if y < (iy + lay.ah) as i32 {
                arrow = -1;
            }
            iy += lay.ah;
        }
        if arrow == 0 {
            for (i, item) in it[..n].iter().enumerate().take(wn.last).skip(wn.first) {
                let h = if rail::on() {
                    rail::row_h(item, cw, ch, env)
                } else {
                    item_h(item, f, sc, env)
                };
                if y >= iy as i32 && y < (iy + h) as i32 {
                    row = i;
                    break;
                }
                iy += h;
            }
            if row == MAX_ITEMS && wn.last < n && y >= iy as i32 {
                arrow = 1;
            }
        }
        if arrow != 0 {
            // ▲·▼ 줄: 가리키거나 누르면 보이는 줄을 한 칸 (구분선·숨긴 줄은 건너뜀, 9.0.23 `hc_mscroll`)
            let mut i = self.sel[l] as isize;
            loop {
                i += arrow as isize;
                if i < 0
                    || i >= n as isize
                    || (!matches!(it[i as usize], Item::Sep) && !env.hidden(it[i as usize]))
                {
                    break;
                }
            }
            if (0..n as isize).contains(&i) {
                self.depth = l;
                self.sel[l] = i as usize;
            }
            return Ev::None;
        }
        if row < n && selectable(&it[row], env) && self.sel[l] != row {
            // 가리킨 줄을 고름 (더 안쪽이 열려 있으면 닫음 — 다시 눌러야 열림). 안쪽을 연 그 줄 위에서는 그대로 둠
            self.depth = l;
            self.sel[l] = row;
        }
        if press & 2 != 0 {
            return self.key(Key::Esc, env);
        }
        if press & 1 != 0 && row < n && selectable(&it[row], env) {
            self.depth = l;
            self.sel[l] = row;
            return self.enter(env);
        }
        // 9.0.23 8.7.5: 롬이 없어 흐린 특수 카트리지 줄도 눌러 이유를 보게 (hit_add … sp_missing_rom)
        if press & 1 != 0
            && row < n
            && let Item::Act(_, a) = it[row]
            && !env.enabled(a)
            && env.missing(a)
        {
            return Ev::Missing(a);
        }
        Ev::None
    }
}

/// PC 포인터(화살표) 그리기: 점 `(x, y)` 가 끝. 크기는 배율 `sc`. 돌려줌 = 그린 사각형
pub fn draw_pointer(c: &mut Canvas<'_>, x: u32, y: u32, sc: u32) -> Rect {
    const ARROW: [&[u8; 11]; 16] = [
        b"X          ",
        b"XX         ",
        b"X.X        ",
        b"X..X       ",
        b"X...X      ",
        b"X....X     ",
        b"X.....X    ",
        b"X......X   ",
        b"X.......X  ",
        b"X........X ",
        b"X.....XXXXX",
        b"X..X..X    ",
        b"X.X X..X   ",
        b"XX  X..X   ",
        b"X    X..X  ",
        b"     XXXX  ",
    ];
    let sc = sc.max(1);
    for (r, row) in ARROW.iter().enumerate() {
        for (cc, &ch) in row.iter().enumerate() {
            let col = match ch {
                b'X' => 0x0010_1010,
                b'.' => 0x00FF_FFFF,
                _ => continue,
            };
            c.fill_rect(x + cc as u32 * sc, y + r as u32 * sc, sc, sc, col);
        }
    }
    Rect {
        x,
        y,
        w: 11 * sc,
        h: 16 * sc,
    }
}


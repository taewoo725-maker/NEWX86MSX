// made in Kim.T.W. 수정일 : 2026-12-19
//! 켠 뒤에 새로 꽂힌 USB 장치 고르기 (계산만). IO 코어가 주소를 준 장치의 설정 서술자를 보고 무엇으로 쓸지 정하고,
//! 미리 잡아 둔 빈 키보드·마우스 손잡이 중 어느 것에 붙일지 고른다.
//!
//! 순서는 처음 열거(`Xhci::enumerate`)와 같다: USB 메모리 → 키보드(+마우스, 무선 수신기) → 마우스 → USB 오디오 → 패드 후보 → 그 밖.

use crate::desc::{self, HidKbd};

/// 새로 꽂힌 장치의 종류 (설정 서술자만 보고 정함)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NewDev {
    /// USB 메모리 (BOT)
    Stick,
    /// 키보드와 마우스가 한 장치의 서로 다른 인터페이스 (로지텍 Unifying 같은 무선 수신기)
    KbdMouse { kbd: HidKbd, mouse: HidKbd },
    /// HID 부트 키보드
    Kbd(HidKbd),
    /// HID 부트 마우스
    Mouse(HidKbd),
    /// USB 오디오(UAC1·UAC2) 재생 장치 (재생 PCM 스트림이 있는 것 — 마이크뿐인 장치는 `Other`). 헤드셋·사운드카드는 볼륨 단추용 HID 를 함께 가져도 패드가 아니라 이것
    Audio,
    /// 그 밖의 HID 나 Xbox 360 — 게임패드일 수 있다(보고 서술자를 받아 봐야 앎)
    MaybePad,
    /// 쓰지 않는 장치
    Other,
}

/// 설정 서술자 `cfg` 로 종류를 정한다.
pub fn classify(cfg: &[u8]) -> NewDev {
    if desc::find_msc_bot(cfg).is_some() {
        return NewDev::Stick;
    }
    match (desc::find_hid_keyboard(cfg), desc::find_hid_mouse(cfg)) {
        (Some(k), Some(m)) if k.iface != m.iface && k.config_value == m.config_value => return NewDev::KbdMouse { kbd: k, mouse: m },
        (Some(k), _) => return NewDev::Kbd(k),
        (None, Some(m)) => return NewDev::Mouse(m),
        (None, None) => {}
    }
    if crate::uac::find_audio(cfg).is_some() {
        return NewDev::Audio;
    }
    if desc::find_xbox360(cfg).is_some() || desc::find_hid_generic(cfg).is_some() {
        return NewDev::MaybePad;
    }
    NewDev::Other
}

/// 빈 손잡이 한 칸의 모습
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Spare {
    /// 장치가 안 붙어 있다
    pub free: bool,
    /// 자기 장치 버퍼(슬롯 문맥·EP0 링)가 있다. 무선 수신기의 마우스 쪽은 키보드 쪽 장치를 같이 쓰므로 없어도 된다
    pub own_dev: bool,
}

/// `kind` 를 붙일 (키보드 칸, 마우스 칸). 둘 다 `None` 이면 빈 손잡이가 없다.
/// - 키보드+마우스: 키보드 칸은 장치 버퍼가 있어야 하고, 마우스 칸은 버퍼 없는 것을 먼저 쓴다(버퍼 있는 칸은 따로 꽂을 마우스 몫으로 남김).
///   키보드 칸이 없으면 마우스만(버퍼 있는 칸), 마우스 칸이 없으면 키보드만 붙인다.
/// - 키보드 / 마우스: 장치 버퍼가 있는 빈 칸.
pub fn pick(kind: &NewDev, kbds: &[Spare], mice: &[Spare]) -> (Option<usize>, Option<usize>) {
    let with_dev = |s: &[Spare]| s.iter().position(|s| s.free && s.own_dev);
    match kind {
        NewDev::KbdMouse { .. } => match with_dev(kbds) {
            Some(k) => (Some(k), mice.iter().position(|s| s.free && !s.own_dev).or_else(|| with_dev(mice))),
            None => (None, with_dev(mice)),
        },
        NewDev::Kbd(_) => (with_dev(kbds), None),
        NewDev::Mouse(_) => (None, with_dev(mice)),
        _ => (None, None),
    }
}


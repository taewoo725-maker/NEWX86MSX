// made in Kim.T.W. 수정일 : 2026-11-24
//! HID 부트 키보드 (USB HID 1.11 부록 B) — 8바이트 보고를 해석해 누름·뗌 사건으로 바꾼다.
//!
//! 보고: `[수식키 비트, 예약, 키1..키6]`. 키 칸은 **지금 눌린 키의 사용 번호**(HID Usage, 키보드 페이지 0x07).
//! 보고마다 이전 보고와 비교해 새로 눌린/뗀 키를 찾는다. 키가 7개 이상이면 장치가 전부 0x01(오버플로)로 채운다.

/// 부트 인터페이스 분류(클래스 3, 하위 1 = 부트, 방식 1 = 키보드 / 2 = 마우스).
pub const CLASS_HID: u8 = 3;
pub const SUBCLASS_BOOT: u8 = 1;
pub const PROTO_KEYBOARD: u8 = 1;
pub const PROTO_MOUSE: u8 = 2;

/// SET_PROTOCOL(부트 프로토콜로) — 클래스 요청.
pub fn set_boot_protocol(iface: u8) -> [u8; 8] {
    [0x21, 0x0B, 0, 0, iface, 0, 0, 0]
}

/// SET_IDLE(0 = 바뀔 때만 보고) — 클래스 요청.
pub fn set_idle(iface: u8) -> [u8; 8] {
    [0x21, 0x0A, 0, 0, iface, 0, 0, 0]
}

/// GET_DESCRIPTOR(보고 서술자 0x22) — 인터페이스 요청. 장치를 설정한 뒤에 보낸다.
pub fn get_report_descriptor(iface: u8, len: u16) -> [u8; 8] {
    let l = len.to_le_bytes();
    [0x81, 0x06, 0, 0x22, iface, 0, l[0], l[1]]
}

/// 수식 키 비트(보고 첫 바이트).
pub mod modifier {
    pub const LCTRL: u8 = 1 << 0;
    pub const LSHIFT: u8 = 1 << 1;
    pub const LALT: u8 = 1 << 2;
    pub const LGUI: u8 = 1 << 3;
    pub const RCTRL: u8 = 1 << 4;
    pub const RSHIFT: u8 = 1 << 5;
    pub const RALT: u8 = 1 << 6;
    pub const RGUI: u8 = 1 << 7;
}

/// 키 사건.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    /// 키를 눌렀다 (HID 사용 번호, 0x04 = A …)
    Down(u8),
    /// 키를 뗐다
    Up(u8),
    /// 수식 키 상태가 바뀌었다 (새 비트 값)
    Modifiers(u8),
}

/// 한 보고에서 생기는 사건은 최대 6(뗌) + 6(누름) + 1(수식키).
pub const MAX_EVENTS: usize = 13;

/// 키보드 상태: 마지막 보고를 기억해 다음 보고와 비교한다.
#[derive(Debug, Default, Clone, Copy)]
pub struct Keyboard {
    mods: u8,
    keys: [u8; 6],
}

impl Keyboard {
    pub const fn new() -> Self {
        Self { mods: 0, keys: [0; 6] }
    }

    /// 새 보고(8바이트 이상)를 넣어 사건들을 `out`에 채우고 개수를 돌려준다. 길이가 모자라거나 오버플로 보고면 0개.
    pub fn update(&mut self, report: &[u8], out: &mut [KeyEvent; MAX_EVENTS]) -> usize {
        if report.len() < 8 {
            return 0;
        }
        let new_keys: [u8; 6] = [report[2], report[3], report[4], report[5], report[6], report[7]];
        // 오버플로(키 7개 이상): 모든 칸이 ErrorRollOver(0x01) — 상태를 바꾸지 않는다.
        if new_keys.iter().all(|&k| k == 0x01) {
            return 0;
        }
        let mut n = 0;
        if report[0] != self.mods {
            self.mods = report[0];
            out[n] = KeyEvent::Modifiers(self.mods);
            n += 1;
        }
        for &k in self.keys.iter().filter(|&&k| k > 3 && !new_keys.contains(&k)) {
            out[n] = KeyEvent::Up(k);
            n += 1;
        }
        for &k in new_keys.iter().filter(|&&k| k > 3 && !self.keys.contains(&k)) {
            out[n] = KeyEvent::Down(k);
            n += 1;
        }
        self.keys = new_keys;
        n
    }
}

/// 마우스 보고 한 번의 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MouseEvent {
    /// 지금 눌린 단추 비트(1 = 왼쪽, 2 = 오른쪽, 4 = 가운데 …)
    pub buttons: u8,
    /// 이번 보고에서 새로 눌린 단추
    pub pressed: u8,
    /// 이번 보고에서 뗀 단추
    pub released: u8,
    /// 이동량(부호 있음, 오른쪽·아래가 +)
    pub dx: i8,
    pub dy: i8,
    /// 휠(위로 +). 보고가 3바이트면 0.
    pub wheel: i8,
}

/// HID 부트 마우스: `[단추 비트, dx, dy, (휠)]`. 단추 변화를 찾기 위해 이전 단추 상태를 기억한다.
#[derive(Debug, Default, Clone, Copy)]
pub struct Mouse {
    buttons: u8,
}

impl Mouse {
    pub const fn new() -> Self {
        Self { buttons: 0 }
    }

    /// 새 보고(3바이트 이상)를 해석한다. 이동도 단추 변화도 없으면 `None`.
    pub fn update(&mut self, report: &[u8]) -> Option<MouseEvent> {
        if report.len() < 3 {
            return None;
        }
        let b = report[0] & 0x1F;
        let e = MouseEvent {
            buttons: b,
            pressed: b & !self.buttons,
            released: self.buttons & !b,
            dx: report[1] as i8,
            dy: report[2] as i8,
            wheel: report.get(3).map_or(0, |&w| w as i8),
        };
        self.buttons = b;
        (e.pressed != 0 || e.released != 0 || e.dx != 0 || e.dy != 0 || e.wheel != 0).then_some(e)
    }
}

/// HID 키보드 사용 번호 → 영문 자판 ASCII(소문자·숫자·기호, Shift 없음). 모르면 `None`.
pub fn usage_to_ascii(u: u8, shift: bool) -> Option<u8> {
    const LOWER: &[u8; 0x38 - 0x04 + 1] = b"abcdefghijklmnopqrstuvwxyz1234567890\n\x1b\x08\t -=[]\\#;'`,./";
    const UPPER: &[u8; 0x38 - 0x04 + 1] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ!@#$%^&*()\n\x1b\x08\t _+{}|~:\"~<>?";
    if !(0x04..=0x38).contains(&u) {
        return None;
    }
    let i = usize::from(u - 0x04);
    Some(if shift { UPPER[i] } else { LOWER[i] })
}


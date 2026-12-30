// made in Kim.T.W. 수정일 : 2026-12-30
//! 키보드 앞단 — 9.0.23 `kernel/fe.c` 의 `fe_push_key`·`process_keys`·`key_event`(창이 없을 때)·`send_msx`·
//! 잃은 뗌 풀기, `uefi/usbkbd.c` 의 USB 부트 보고 → 세트 1 스캔 코드 (S1b).
//!
//! 흐름: PS/2·USB → [`Keyboard::push`](세트 1 바이트) → 프레임마다 [`Keyboard::frame`]:
//! 바이트 해석(E0·E1·넘침) → 키 사건(단축키는 먹음, 오른쪽 Alt 혼자 = CODE) → MSX 큐 → [`Input`](누름 규칙) → 키 행렬.
//! 메뉴·창이 아직 없으므로(S2) 단축키는 "MSX 로 안 보냄"만 하고, 동작은 [`Keyboard::take_action`] 으로 껍데기에 알린다.

use crate::act::Act;
use crate::input::Input;
use crate::shortcuts::Shortcuts;

/// 스캔 코드 → 글자 (9.0.23 `sc_ascii`, 단축키 가상 키용)
static SC_ASCII: [u8; 0x40] = *b"\0\x001234567890\0\0\0\0qwertyuiop\0\0\0\0asdfghjkl\0\0\0\0\0zxcvbnm\0\0\0\0\0\0\0\0\0\0\0\0\0";

/// 키보드 앞단.
pub struct Keyboard {
    kq: [u8; 256],
    kq_head: u8,
    kq_tail: u8,
    mq: [u8; 256],
    mq_head: u8,
    mq_tail: u8,
    msx_held: [bool; 256],
    key_down: [bool; 256],
    consumed: [bool; 256],
    key_t: [u32; 256],
    mods: u8,
    ralt_down: bool,
    ralt_other: bool,
    rctrl_down: bool,
    rctrl_other: bool,
    /// 대우 CPC-400·400S (한글 폰트 롬 256KB, 9.0.23 `M->kanji_hi_mask == 0x7F`): RCtrl 은 MSX CTRL 로 안 가고, 혼자 눌렀다 떼면 MSX Shift+Select(한자 변환)
    pub rctrl_kanji: bool,
    /// LAlt+↑+↓ 같이 = 무음 (9.0.23 `volume = vol_undo; muted = !muted_undo`) — 껍데기가 [`Keyboard::take_mute_undo`] 로 받는다
    mute_undo: bool,
    e0: bool,
    e1: u8,
    tm_key: i16,
    tm_rep: bool,
    tm_seen: bool,
    key_hw_ms: u32,
    prev_frame_ms: u32,
    /// USB 키보드 신호를 받은 적 있음 (9.0.23 `fe_usb_kbd_seen` — PS/2 잃은 뗌 추정을 끔)
    pub usb_seen: bool,
    pub input: Input,
    action: Option<Act>,
    /// 단축키 표 (기본 = 9.0.23 `sc_def`, INI `Shortcuts2` 로 바뀜)
    pub shortcuts: Shortcuts,
    /// 영상이 MSX 화면에 나오는 중: Q 를 MSX 로 안 보내고 보기 단계 바꾸기(슈퍼임포즈·전체 화면)로 ([`Keyboard::take_full_key`])
    pub full_key_on: bool,
    full_key: bool,
    /// 게임 화면 위에 작은 데이터 레코더가 떠 있음: Esc 를 MSX 로 안 보내고 그 창을 닫는다 ([`Keyboard::take_esc`])
    pub esc_on: bool,
    esc: bool,
    /// 받은 바이트 수 (진단)
    pub bytes_in: u32,
    /// 들어온 바이트 큐가 가득 차 버린 것이 있음 — 뗌을 잃었을 수 있어 다 처리한 뒤 모든 키를 뗀 것으로
    kq_over: bool,
    /// 키 상태를 처음으로 돌린 횟수 — USB 해석기([`UsbKbd`])가 보고 옛 보고 기억을 버린다
    epoch: u32,
}

impl Keyboard {
    /// `layout` = PC 키보드 배열(9.0.23 ini `KeyLayout`, 기본 0 한국), `mkbd` = 기종 키보드([`crate::keymap::detect`]).
    pub fn new(layout: u8, mkbd: u8) -> Self {
        Self {
            kq: [0; 256],
            kq_head: 0,
            kq_tail: 0,
            mq: [0; 256],
            mq_head: 0,
            mq_tail: 0,
            msx_held: [false; 256],
            key_down: [false; 256],
            consumed: [false; 256],
            key_t: [0; 256],
            mods: 0,
            ralt_down: false,
            ralt_other: false,
            rctrl_down: false,
            rctrl_other: false,
            rctrl_kanji: false,
            mute_undo: false,
            e0: false,
            e1: 0,
            tm_key: -1,
            tm_rep: false,
            tm_seen: false,
            key_hw_ms: 0,
            prev_frame_ms: 0,
            usb_seen: false,
            input: Input::new(layout, mkbd),
            action: None,
            shortcuts: Shortcuts::new(),
            full_key_on: false,
            full_key: false,
            esc_on: false,
            esc: false,
            bytes_in: 0,
            kq_over: false,
            epoch: 0,
        }
    }

    /// 세트 1 바이트 하나 넣기 (9.0.23 `fe_push_key` — 가득 차면 버리고, 뗌을 잃었을 수 있으니 다음 처리 끝에 모든 키를 뗌)
    pub fn push(&mut self, c: u8) {
        let h = self.kq_head;
        if h.wrapping_add(1) != self.kq_tail {
            self.kq[usize::from(h)] = c;
            self.kq_head = h.wrapping_add(1);
            self.bytes_in = self.bytes_in.wrapping_add(1);
        } else {
            self.kq_over = true;
        }
    }

    /// 사용자 키 배치를 바꾼다 (9.0.23 `km_apply` → `input_init`: 입력 상태도 처음부터)
    pub fn set_remap(&mut self, r: &[u8; 256]) {
        let (l, m) = (self.input.km.layout, self.input.km.mkbd);
        self.input = Input::new(l, m);
        self.input.km.set_remap(r);
        self.input.km.init(&mut self.input.ks);
    }

    /// PC 키가 지금 눌려 있는가(스캔 코드 인덱스, E0 붙은 키는 +0x80) — 키보드 조이스틱이 본다 (9.0.23 `key_down[]`)
    pub fn key_down(&self) -> &[bool; 256] {
        &self.key_down
    }

    /// 영상 전체 화면 키(Q)를 눌렀나 (한 번만 참)
    pub fn take_full_key(&mut self) -> bool {
        core::mem::take(&mut self.full_key)
    }

    /// 작은 데이터 레코더를 닫는 Esc 를 눌렀나 (한 번만 참)
    pub fn take_esc(&mut self) -> bool {
        core::mem::take(&mut self.esc)
    }

    /// 단축키 동작 하나 꺼내기
    pub fn take_action(&mut self) -> Option<Act> {
        self.action.take()
    }

    /// LAlt+↑+↓ 를 같이 눌렀나 (한 번만 참): 껍데기는 음량을 먼저 누른 키 앞의 값(`vol_undo`)으로 되돌리고 무음을 그 앞 값의 반대로 (9.0.23 `key_event`)
    pub fn take_mute_undo(&mut self) -> bool {
        core::mem::take(&mut self.mute_undo)
    }

    /// LAlt+↑+↓ 같이 누름을 알림. 먼저 누른 키의 음량 동작이 아직 껍데기에 안 갔으면(같은 프레임) 음량은 안 바뀐 것이므로
    /// 그 동작을 무음 뒤집기(`Mute`)로 바꾼다 — 9.0.23 은 키마다 바로 do_action 하므로 결과가 같다
    fn mute_combo(&mut self, key: usize) {
        self.consumed[key] = true;
        if matches!(self.action, Some(Act::VolUp | Act::VolDown)) {
            self.action = Some(Act::Mute);
        } else {
            self.mute_undo = true;
        }
    }

    /// 메뉴 막대·창이 떠 있는 동안의 PC 키 하나 (9.0.23 `key_event` 의 `ui_active()` 길 앞부분): MSX 로는 아무것도 보내지 않고
    /// 눌린 키·수식 키만 따라가며 단축키를 먼저 본다. `key` = 세트 1 번호(확장 키 + 0x80)
    pub fn ui_key(&mut self, key: usize, press: bool) -> UiKey {
        let key = key & 0xFF;
        let was = self.key_down[key];
        self.key_down[key] = press;
        let mb = Self::mod_bit(key);
        if mb != 0 {
            if press {
                self.mods |= mb;
            } else {
                self.mods &= !mb;
            }
        }
        if !press {
            self.consumed[key] = false;
            return UiKey::None;
        }
        if was && self.consumed[key] {
            return UiKey::Eaten; // 단축키로 먹은 키의 자동 반복 (9.0.23: 창·메뉴에서는 하드웨어 반복을 버림)
        }
        if (key == 0xC8 || key == 0xD0)
            && self.mods & 0x10 != 0
            && self.key_down[if key == 0xC8 { 0xD0 } else { 0xC8 }]
        {
            self.consumed[key] = true;
            return UiKey::MuteUndo;
        }
        if mb == 0
            && key != 0xB8
            && let Some(a) = self.find_shortcut(self.key_vk(key))
        {
            self.consumed[key] = true;
            return UiKey::Shortcut(a);
        }
        UiKey::None
    }

    fn key_vk(&self, key: usize) -> u8 {
        vk_of(key, self.mods)
    }

    fn find_shortcut(&self, vk: u8) -> Option<Act> {
        shortcut_of(&self.shortcuts, vk, self.mods)
    }

    fn send_msx(&mut self, key: usize, press: bool) {
        let key = key & 0xFF;
        if press && self.msx_held[key] {
            return; // 이미 눌린 키의 자동 반복은 쌓지 않음
        }
        if (self.mq_head.wrapping_add(3) == self.mq_tail
            || self.mq_head.wrapping_add(2) == self.mq_tail)
            && press
        {
            return; // 큐가 거의 차면 눌림만 버림 (뗌은 지킴)
        }
        self.msx_held[key] = press;
        if key & 0x80 != 0 {
            self.mq[usize::from(self.mq_head)] = 0xE0;
            self.mq_head = self.mq_head.wrapping_add(1);
        }
        self.mq[usize::from(self.mq_head)] = (key & 0x7F) as u8 | if press { 0 } else { 0x80 };
        self.mq_head = self.mq_head.wrapping_add(1);
    }

    fn mod_bit(key: usize) -> u8 {
        match key {
            0x2A => 0x01,
            0x36 => 0x02,
            0x1D => 0x04,
            0x9D => 0x08,
            0x38 => 0x10,
            0xB8 => 0x20,
            _ => 0,
        }
    }

    /// 9.0.23 `key_event` — 메뉴·창이 없을 때의 길
    fn key_event(&mut self, key: usize, press: bool, now: u32) {
        let mut was = self.key_down[key];
        if press && was && now.wrapping_sub(self.key_t[key]) > 1100 {
            was = false; // 뗌을 잃고 눌린 채 남은 키 → 새로 누른 것으로
        }
        self.key_t[key] = now;
        if press && was && !self.usb_seen {
            self.tm_seen = true;
        }
        self.key_down[key] = press;
        let mb = Self::mod_bit(key);
        if mb != 0 {
            if press {
                self.mods |= mb;
            } else {
                self.mods &= !mb;
            }
        }
        if press && self.ralt_down && key != 0xB8 {
            self.ralt_other = true;
        }
        if press && self.rctrl_down && key != 0x9D {
            self.rctrl_other = true;
        }
        // LAlt + ↑↓ 같이 = 무음 (먹음 — 음량은 먼저 누른 키 앞으로 되돌리고 무음 뒤집기, 9.0.23 4.0.34)
        if press
            && (key == 0xC8 || key == 0xD0)
            && self.mods & 0x10 != 0
            && self.key_down[if key == 0xC8 { 0xD0 } else { 0xC8 }]
        {
            self.mute_combo(key);
            return;
        }
        // 오른쪽 Alt
        if key == 0xB8 && self.input.km.altgr_layout() {
            if press {
                self.send_msx(0xB8, true);
            } else if self.msx_held[0xB8] {
                self.send_msx(0xB8, false);
            }
            return;
        }
        if key == 0xB8 {
            if press {
                if !self.ralt_down {
                    self.ralt_down = true;
                    self.ralt_other = false;
                }
                return;
            }
            self.ralt_down = false;
            if !self.ralt_other {
                self.send_msx(0xB8, true); // 혼자 눌렀다 떼면 한글/KANA (MSX CODE)
                self.send_msx(0xB8, false);
            }
            return;
        }
        // 대우 CPC-400·400S (한글 폰트 롬 256KB): RCtrl(한자)을 혼자 눌렀다 떼면 MSX Shift+Select = 한자 변환. 다른 키와 함께 누르면(RCtrl+F2 같은 단축키)
        // 아무것도 보내지 않음. 이 기종에서는 RCtrl 이 MSX CTRL 로 가지 않음 (9.0.23 fe.c key_event)
        if key == 0x9D && self.rctrl_kanji {
            if press {
                if !self.rctrl_down {
                    self.rctrl_down = true;
                    self.rctrl_other = false;
                }
                return;
            }
            self.rctrl_down = false;
            if !self.rctrl_other {
                self.send_msx(0x2A, true);
                self.send_msx(0xC9, true);
                self.send_msx(0xC9, false);
                self.send_msx(0x2A, false);
            }
            return;
        }
        if !press {
            if self.consumed[key] {
                self.consumed[key] = false;
                if self.msx_held[key] {
                    self.send_msx(key, false);
                }
                return;
            }
            self.send_msx(key, false);
            return;
        }
        if key == 0x10 && self.full_key_on && self.mods == 0 {
            self.consumed[key] = true;
            self.full_key |= !was; // 길게 눌러도 한 번
            return;
        }
        if key == 0x01 && self.esc_on && self.mods == 0 && !was {
            self.consumed[key] = true;
            self.esc = true;
            return;
        }
        if key == 0x01 && was && self.consumed[key] {
            return; // 창을 닫은 Esc 를 길게 눌러도 MSX 로 새지 않게
        }
        // 윈도우+H = 도움말 (창에서는 그 화면 설명 — 창 쪽에서 따로 받음)
        if key == 0x23 && (self.key_down[0xDB] || self.key_down[0xDC]) {
            self.consumed[key] = true;
            self.action = Some(Act::Help);
            return;
        }
        if let Some(a) = self.find_shortcut(self.key_vk(key)) {
            self.consumed[key] = true;
            // 녹화·녹음·화면 저장은 길게 눌러도 한 번만 (자동 반복이 시작·중단을 계속 뒤집던 것)
            if !(was && runs_in_place(a)) {
                self.action = Some(a);
            }
            return;
        }
        self.send_msx(key, true);
    }

    fn e0_twin(k: usize) -> bool {
        matches!(
            k & 0x7F,
            0x1C | 0x1D
                | 0x35
                | 0x38
                | 0x47
                | 0x48
                | 0x49
                | 0x4B
                | 0x4D
                | 0x4F
                | 0x50
                | 0x51
                | 0x52
                | 0x53
        )
    }
    /// E0 를 잃었거나 잘못 붙은 신호를 짝 키로 (9.0.23 `e0_fix`)
    fn e0_fix(&self, key: usize, press: bool) -> usize {
        if !Self::e0_twin(key) {
            return key;
        }
        let tw = key ^ 0x80;
        if press && key & 0x80 != 0 {
            return key;
        }
        if !self.key_down[key] && self.key_down[tw] {
            tw
        } else {
            key
        }
    }

    /// 화면 위 창이 열리거나 닫힐 때: 눌려 있던 키를 모두 놓고(창이 떠 있는 동안 MSX 는 키를 못 받아 뗌 신호를 잃으므로) 사용자 키 배치는 그대로.
    pub fn release_all(&mut self, remap: &[u8; 256], kbd: &mut [u8; 16]) {
        self.resync(kbd);
        self.kq_head = 0;
        self.kq_tail = 0;
        self.tm_key = -1;
        self.set_remap(remap);
    }

    /// 키 상태를 처음으로 (키보드 버퍼 넘침 — 9.0.23 `key_resync`)
    fn resync(&mut self, kbd: &mut [u8; 16]) {
        self.e0 = false;
        self.e1 = 0;
        self.mods = 0;
        self.ralt_down = false;
        self.rctrl_down = false;
        self.key_down = [false; 256];
        self.consumed = [false; 256];
        // MSX 로 보낸 눌림 기억도 함께: 창이 떠 있는 동안의 뗌은 여기로 안 오므로, 남겨 두면 창을 닫은 뒤 처음 누른 Ctrl·Shift 를 "이미 눌림"으로 버린다
        self.msx_held = [false; 256];
        self.epoch = self.epoch.wrapping_add(1);
        self.mq_head = 0;
        self.mq_tail = 0;
        let (l, m) = (self.input.km.layout, self.input.km.mkbd);
        self.input = Input::new(l, m);
        *kbd = [0xFF; 16];
    }

    /// 프레임마다 (9.0.23 `fe_frame_body` 의 `process_keys` + 잃은 뗌 풀기). MSX 프레임 실행 **전에** 부른다.
    /// `now` = 밀리초 시계, `frame` = MSX 프레임 수, `reads` = 행마다 Z80 이 읽은 횟수, `kbd` = MSX 키 행렬(갱신됨).
    pub fn frame(&mut self, now: u32, frame: u64, reads: &[u32; 11], kbd: &mut [u8; 16]) {
        self.process(now, frame, reads, kbd);
        // 뗌 신호를 잃은 키 풀기: PS/2 는 마지막 키 하나만 자동 반복 — 반복이 0.4 초 끊기거나 1.1 초 지나도 시작 안 되면 뗀 것으로
        let fg = if self.prev_frame_ms != 0 {
            now.wrapping_sub(self.prev_frame_ms)
        } else {
            0
        };
        self.prev_frame_ms = now;
        if !self.usb_seen
            && self.tm_key >= 0
            && self.key_down[self.tm_key as usize]
            && fg < 150
            && self.kq_head == self.kq_tail
            && (self.tm_rep || self.tm_seen)
            && now.wrapping_sub(self.key_hw_ms) >= if self.tm_rep { 400 } else { 1100 }
        {
            let k = self.tm_key as usize;
            self.tm_key = -1;
            self.key_event(k, false, now);
        }
    }

    fn process(&mut self, now: u32, frame: u64, reads: &[u32; 11], kbd: &mut [u8; 16]) {
        while self.kq_tail != self.kq_head {
            let c = self.kq[usize::from(self.kq_tail)];
            self.kq_tail = self.kq_tail.wrapping_add(1);
            if self.e1 > 0 {
                self.e1 -= 1;
                if self.e1 == 0 {
                    self.key_event(0x7F, true, now); // Pause
                    self.key_event(0x7F, false, now);
                }
                continue;
            }
            if c == 0xE1 {
                self.e1 = 5;
                continue;
            }
            if c == 0xE0 {
                self.e0 = true;
                continue;
            }
            if c == 0x00 || c == 0xFF {
                self.resync(kbd); // 키보드 버퍼 넘침: 바이트를 잃었음
                return;
            }
            if matches!(c, 0xFA | 0xFE | 0xEE) {
                self.e0 = false;
                continue;
            }
            if !self.e0 && matches!(c, 0xF1 | 0xF2) {
                // 한국어 106 자판의 한자(F1)·한/영(F2): 누를 때 한 번만 오고 뗌이 없다 → 눌렀다 뗀 것으로 (USB 의 LANG2·LANG1 과 같은 키)
                let k = if c == 0xF2 { 0xB8 } else { 0x9D };
                self.key_event(k, true, now);
                self.key_event(k, false, now);
                continue;
            }
            let press = c & 0x80 == 0;
            let mut key = usize::from(c & 0x7F) | if self.e0 { 0x80 } else { 0 };
            self.e0 = false;
            if key == 0xAA || key == 0xB6 {
                continue; // 가짜 Shift
            }
            key = self.e0_fix(key, press);
            self.key_hw_ms = now;
            if press {
                if key as i16 != self.tm_key {
                    self.tm_key = key as i16;
                    self.tm_rep = false;
                } else {
                    self.tm_rep = true;
                }
            } else if key as i16 == self.tm_key {
                self.tm_key = -1;
            }
            self.key_event(key, press, now);
        }
        if core::mem::take(&mut self.kq_over) {
            self.resync(kbd);
        }
        while self.mq_tail != self.mq_head {
            if !self
                .input
                .byte(frame, reads, self.mq[usize::from(self.mq_tail)])
            {
                break;
            }
            self.mq_tail = self.mq_tail.wrapping_add(1);
        }
        self.input.frame(frame, reads, kbd);
    }
}

/// 메뉴·창이 떠 있을 때 키 하나의 뜻 ([`Keyboard::ui_key`])
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiKey {
    /// 단축키 아님 — 메뉴·창이 키로 쓴다
    None,
    /// 단축키로 먹은 키의 반복 (아무것도 안 함)
    Eaten,
    /// LAlt+↑+↓ 같이 = 무음 (9.0.23 `vol_undo`)
    MuteUndo,
    /// 단축키
    Shortcut(Act),
}

/// USB 보고 두 개의 차이 → 세트 1 키 사건 (수식 키 먼저, 그다음 뗀 키, 눌린 키 — 9.0.23 `usbkbd.c` `report` 와 같은 차례). `f(키 번호, 누름)`, 확장 키는 + 0x80
pub fn usb_diff(prev: &[u8; 8], r: &[u8; 8], mut f: impl FnMut(usize, bool)) {
    if r[2] == 0x01 {
        return; // 롤오버 오류 보고
    }
    let key = |sc: u16| usize::from((sc & 0x7F) as u8) | if sc & 0xFF00 != 0 { 0x80 } else { 0 };
    let mc = r[0] ^ prev[0];
    for (b, &sc) in MOD2SC.iter().enumerate() {
        if mc & (1 << b) != 0 {
            f(key(sc), (r[0] >> b) & 1 != 0);
        }
    }
    for &p in &prev[2..] {
        if p > 3 && !r[2..].contains(&p) && usage_sc(p) != 0 {
            f(key(usage_sc(p)), false);
        }
    }
    for &u in &r[2..] {
        if u > 3 && !prev[2..].contains(&u) && usage_sc(u) != 0 {
            f(key(usage_sc(u)), true);
        }
    }
}

/// 세트 1 키 번호(확장 키 + 0x80) → 메뉴 키 (9.0.23 `menu_key` 가 보는 키: ↑↓←→ Enter Esc, 믹서의 `[` `]` `\`)
pub fn menu_key_of(key: usize) -> Option<crate::overlay::Key> {
    use crate::overlay::Key;
    match key {
        0x48 | 0xC8 => Some(Key::Up),
        0x50 | 0xD0 => Some(Key::Down),
        0x1C | 0x9C => Some(Key::Enter),
        0x4B | 0xCB => Some(Key::Left),
        0x4D | 0xCD => Some(Key::Right),
        0x1A => Some(Key::PanLeft),
        0x1B => Some(Key::PanRight),
        0x2B => Some(Key::PanCenter),
        0x39 => Some(Key::Space),
        0x0F => Some(Key::Tab),
        0x02..=0x09 => Some(Key::Num(key as u8 - 0x02 + 1)),
        0x01 => Some(Key::Esc),
        _ => None,
    }
}

/// USB 부트 키보드 보고(8 바이트) → 세트 1 (9.0.23 `usbkbd.c` `report`). 장치마다 하나.
#[derive(Default, Clone)]
pub struct UsbKbd {
    prev: [u8; 8],
    /// `prev` 를 받은 때의 [`Keyboard`] 상태 번호 (바뀌었으면 그 사이 뗀 것을 못 봤으므로 `prev` 를 버림)
    epoch: u32,
}

/// HID 사용 코드 → 세트 1 (0xE0xx = 확장 키). Pause(0x48)는 E0 46 (PS/2 의 E1 묶음은 뗌이 없어 쓰지 않음 — 단축키 표에서는 둘 다 Pause)
static HID2SC: [u16; 0x66] = [
    0, 0, 0, 0, 0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31,
    0x18, 0x19, 0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C, 0x02, 0x03, 0x04, 0x05,
    0x06, 0x07, 0x08, 0x09, 0x0A, 0x0B, 0x1C, 0x01, 0x0E, 0x0F, 0x39, 0x0C, 0x0D, 0x1A, 0x1B, 0x2B,
    0x2B, 0x27, 0x28, 0x29, 0x33, 0x34, 0x35, 0x3A, 0x3B, 0x3C, 0x3D, 0x3E, 0x3F, 0x40, 0x41, 0x42,
    0x43, 0x44, 0x57, 0x58, 0xE037, 0x46, 0xE046, 0xE052, 0xE047, 0xE049, 0xE053, 0xE04F, 0xE051,
    0xE04D, 0xE04B, 0xE050, 0xE048, 0x45, 0xE035, 0x37, 0x4A, 0x4E, 0xE01C, 0x4F, 0x50, 0x51, 0x4B,
    0x4C, 0x4D, 0x47, 0x48, 0x49, 0x52, 0x53, 0x56, 0xE05D,
];
static MOD2SC: [u16; 8] = [0x1D, 0x2A, 0x38, 0xE05B, 0xE01D, 0x36, 0xE038, 0xE05C];

/// USB 보고의 키(HID 사용 코드) → 키 표 번호(세트 1, 확장 키는 + 0x80) — 키 편집기가 PC 키를 받을 때
pub fn usage_key(u: u8) -> Option<u8> {
    let sc = usage_sc(u);
    (sc != 0).then_some((sc & 0x7F) as u8 | if sc & 0xFF00 != 0 { 0x80 } else { 0 })
}

/// USB 보고의 수식 키 비트(0~7) → 키 표 번호
pub fn mod_key(bit: usize) -> u8 {
    let sc = MOD2SC[bit & 7];
    (sc & 0x7F) as u8 | if sc & 0xFF00 != 0 { 0x80 } else { 0 }
}

fn usage_sc(u: u8) -> u16 {
    match u {
        u if u < 0x66 => HID2SC[usize::from(u)],
        0x87 => 0x73,   // 국제 1: 일본어 _ (ろ)
        0x88 => 0x70,   // 국제 2: かな
        0x89 => 0x7D,   // 국제 3: ¥
        0x8A => 0x79,   // 국제 4: 変換
        0x8B => 0x7B,   // 국제 5: 無変換
        0x90 => 0xE038, // LANG1 한/영
        0x91 => 0xE01D, // LANG2 한자
        _ => 0,
    }
}

impl UsbKbd {
    fn emit(kb: &mut Keyboard, sc: u16, press: bool) {
        kb.usb_seen = true;
        if sc == 0 {
            return;
        }
        if sc & 0xFF00 != 0 {
            kb.push(0xE0);
        }
        kb.push((sc & 0x7F) as u8 | if press { 0 } else { 0x80 });
    }

    /// 보고 하나 (수식 키 + 예약 + 키 6개). 앞 보고와의 차이로 누름·뗌.
    pub fn report(&mut self, r: &[u8; 8], kb: &mut Keyboard) {
        if self.epoch != kb.epoch {
            self.epoch = kb.epoch;
            self.prev = [0; 8]; // 창이 떠 있던 동안의 뗌은 여기로 안 왔다: 지금 보고에 있는 키만 눌린 것
        }
        if r[2] == 0x01 {
            return; // 롤오버 오류 보고
        }
        let mc = r[0] ^ self.prev[0];
        for (b, &sc) in MOD2SC.iter().enumerate() {
            if mc & (1 << b) != 0 {
                Self::emit(kb, sc, (r[0] >> b) & 1 != 0);
            }
        }
        for &p in &self.prev[2..] {
            if p > 3 && !r[2..].contains(&p) {
                Self::emit(kb, usage_sc(p), false);
            }
        }
        for &u in &r[2..] {
            if u > 3 && !self.prev[2..].contains(&u) {
                Self::emit(kb, usage_sc(u), true);
            }
        }
        self.prev = *r;
    }
}

/// 키 표 번호(세트 1, 확장 키 + 0x80)와 수식 키 → 가상 키 번호 (단축키 표가 쓰는 번호, 9.0.23 `key_vk`)
pub fn vk_of(key: usize, mods: u8) -> u8 {
    if (0x3B..=0x44).contains(&key) {
        return 0x70 + (key - 0x3B) as u8; // F1~F10
    }
    match key {
        0x57 => return 0x7A,
        0x58 => return 0x7B,
        0x46 => return 0x91,
        0xC6 => return if mods & 0x0C != 0 { 0x03 } else { 0x13 },
        0x7F => return 0x13,
        0xB7 => return 0x2C,
        0x1C | 0x9C => return 0x0D,
        0xDD => return 0x5D,
        0xC8 => return 0x26,
        0xD0 => return 0x28,
        0xCB => return 0x25,
        0xCD => return 0x27,
        0xD2 => return 0x2D,
        0xD3 => return 0x2E,
        0xC7 => return 0x24,
        0xCF => return 0x23,
        0xC9 => return 0x21,
        0xD1 => return 0x22,
        0x0C | 0x4A => return 0xBD,
        0x0D | 0x4E => return 0xBB,
        _ => {}
    }
    if (0x02..=0x0B).contains(&key) {
        return if key == 0x0B {
            b'0'
        } else {
            b'1' + (key - 2) as u8
        };
    }
    if key < 0x40 && SC_ASCII[key] >= b'a' {
        return SC_ASCII[key] - 32;
    }
    0
}

/// 단축키 표에서 찾기 (9.0.23 `find_shortcut`). 없으면 `None`
pub fn shortcut_of(sc: &Shortcuts, vk: u8, mods: u8) -> Option<Act> {
    match sc.find(vk, mods) {
        Act::None => None,
        a => Some(a),
    }
}

/// 동작 `a` 에 붙은 키가 지금 눌려 있는가 — 누르는 동안만 하는 단축키(최대 속도)를 손을 떼면 멈추게
pub fn held(sc: &Shortcuts, down: &[bool; 256], a: Act) -> bool {
    let Some((vk, mods)) = sc.key_of(a) else {
        return false;
    };
    let now = (0..256).filter(|&k| down[k]).fold(0u8, |m, k| m | mod_bit_of(k));
    now & mods == mods && (0..256).any(|k| down[k] && mod_bit_of(k) == 0 && vk_of(k, now) == vk)
}

/// 수식 키의 비트 (01 LShift · 02 RShift · 04 LCtrl · 08 RCtrl · 10 LAlt · 20 RAlt), 수식 키가 아니면 0
pub fn mod_bit_of(key: usize) -> u8 {
    Keyboard::mod_bit(key)
}

/// 창을 띄우지 않고, 창이 떠 있어도 **창을 둔 채** 그 자리에서 하는 단축키 (9.0.23 `key_event` 5.3.36): 화면 저장·소리 저장·영상 녹화
pub fn runs_in_place(a: Act) -> bool {
    matches!(a, Act::Screenshot | Act::AudioRec | Act::VidRec)
}

/// 창을 띄우지 않는 단축키 — 글자를 쓰는 창에서도 바로 실행 (마스터님 2026-12-08): 위의 것 + 상태 바로 저장·불러오기 + 프린터
pub fn is_quick(a: Act) -> bool {
    runs_in_place(a)
        || matches!(
            a,
            Act::QuickSave
                | Act::QuickLoad
                | Act::PrnOff
                | Act::PrnText
                | Act::PrnRaw
                | Act::PrnEnd
                | Act::PrnTear
                | Act::PrnPop(_)
        )
}

/// 창이 떠 있을 때 단축키를 창보다 먼저 받는 범위
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HotMode {
    /// 창이 키를 모두 받는다 (메뉴 막대처럼 단축키를 스스로 보는 곳, 키를 잡는 중인 창)
    Off,
    /// F10(메뉴)과 바로 하는 단축키([`is_quick`])만 먼저 — 글자를 쓰는 창 (9.0.23: F10 은 글자를 먼저 받는 창에서도 메뉴를 다시 엶)
    MenuOnly,
    /// 창을 둔 채 하는 단축키([`runs_in_place`])만 — 확인·알림 창
    InPlace,
    /// 모든 단축키를 먼저 (9.0.23 `key_event`: 창의 키 처리보다 `find_shortcut` 이 먼저)
    All,
}

/// [`HotKeys::ev`] 의 답
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hot {
    /// 창에 넘김
    Pass,
    /// 단축키로 먹은 키의 뗌·자동 반복 — 창에도 주지 않음
    Eat,
    /// 단축키 — 창에 주지 않고 이 동작을
    Act(Act),
}

/// 창이 떠 있는 동안의 단축키 거르개: 키 사건(누름·뗌)을 차례로 받아 수식 키를 따라가고, 단축키면 그 동작을 알려 준다
#[derive(Clone, Copy, Debug)]
pub struct HotKeys {
    sc: Shortcuts,
    mods: u8,
    consumed: [bool; 256],
    pub mode: HotMode,
    /// 마지막으로 단축키가 된 키 (길게 누름 — 전면창 LAlt+↑↓ 음량 되풀이)
    last: usize,
}

impl HotKeys {
    pub fn new(sc: Shortcuts, mode: HotMode) -> Self {
        Self {
            sc,
            mods: 0,
            consumed: [false; 256],
            mode,
            last: 0,
        }
    }

    /// 지금 눌려 있는 수식 키 (키 사건을 [`HotKeys::ev`] 로 받아 따라간 것 — 단축키 편집기가 새 조합을 잡을 때)
    /// 마지막으로 단축키가 된 키를 아직 누르고 있나 (뗌이 오면 거짓)
    pub fn last_held(&self) -> bool {
        self.consumed[self.last]
    }

    pub fn mods(&self) -> u8 {
        self.mods
    }

    /// 단축키 표를 바꾼다 (단축키 편집기가 실행 중 표를 고쳤을 때 — 눌린 수식 키·먹은 키는 그대로)
    pub fn set_table(&mut self, sc: Shortcuts) {
        self.sc = sc;
    }

    /// 키 사건 하나 (`key` = 세트 1 번호, 확장 키 + 0x80)
    pub fn ev(&mut self, key: usize, press: bool) -> Hot {
        let key = key & 0xFF;
        let mb = Keyboard::mod_bit(key);
        if mb != 0 {
            if press {
                self.mods |= mb;
            } else {
                self.mods &= !mb;
            }
            return Hot::Pass;
        }
        if !press {
            return if core::mem::take(&mut self.consumed[key]) {
                Hot::Eat
            } else {
                Hot::Pass
            };
        }
        if self.consumed[key] {
            return Hot::Eat; // 먹은 키의 자동 반복
        }
        if self.mode == HotMode::Off || key == 0xB8 {
            return Hot::Pass;
        }
        match shortcut_of(&self.sc, vk_of(key, self.mods), self.mods) {
            Some(a)
                if match self.mode {
                    HotMode::All => true,
                    HotMode::MenuOnly => a == Act::Menu || is_quick(a),
                    HotMode::InPlace => runs_in_place(a),
                    HotMode::Off => false,
                } =>
            {
                self.consumed[key] = true;
                self.last = key;
                Hot::Act(a)
            }
            _ => Hot::Pass,
        }
    }
}


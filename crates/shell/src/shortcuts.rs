// made in Kim.T.W. 수정일 : 2026-12-30
//! 단축키 표 — 9.0.23 `kernel/fe.c` 의 `sc_def`(blueMSX 기본 단축키 + X86MSX 메뉴 키)·`sc_tab`(바꿀 수 있는 표)·`find_shortcut`,
//! `fe_tools.inc` 의 `combo_name`·`sc_save`(INI `Shortcuts2`: 칸마다 vk·수식 키 16진 4글자)·`sc_load_n`.
//!
//! 칸 순서·칸 수(75)는 9.0.23 `sc_def` 와 같다(INI `Shortcuts2` 가 칸 번호로 저장됨). 담긴 동작과 기본 키는 R 의 것이고, 쓰지 않는 칸은 `Act::None`. 수식 키 비트:
//! 01 LShift · 02 RShift · 04 LCtrl · 08 RCtrl · 10 LAlt · 20 RAlt. 가상 키(vk)는 윈도 가상 키 번호(F1 = 70h … F12 = 7Bh).

use crate::act::Act;

/// 칸 하나: (가상 키, 수식 키, 동작)
pub type Def = (u8, u8, Act);

/// R 의 기본 단축키 (마스터님 2026-12-09: 키를 정해 둔 동작만, 나머지 칸은 `Act::None`). 칸 번호는 바꾸지 않는다
pub const DEF: [Def; 75] = [
    (0x79, 0x00, Act::Menu), // 0
    (0x5D, 0x00, Act::Menu), // 1
    (0x13, 0x00, Act::RunPause), // 2
    (0, 0, Act::None), // 3
    (0x71, 0x10, Act::HardReset), // 4
    (0x71, 0x04, Act::SoftReset), // 5
    (0x2E, 0x14, Act::FullReset), // 6
    (0x26, 0x10, Act::VolUp), // 7
    (0x28, 0x10, Act::VolDown), // 8
    (0, 0, Act::None), // 9
    (0, 0, Act::None), // 10
    (0x74, 0x04, Act::Inspect), // 11 (LCtrl+F5 — 2026-12-29)
    (0x7B, 0x01, Act::TurboHold), // 12 (LShift+F12 — 2026-12-11 마스터님: F9 는 MIDI 전면창이 씀)
    (0x7B, 0x02, Act::SpeedNormal), // 13 (RShift+F12)
    (0, 0, Act::None), // 14
    (0, 0, Act::None), // 15
    (0, 0, Act::None), // 16
    (0x75, 0x00, Act::Slots), // 17
    (0, 0, Act::None), // 18
    (0, 0, Act::None), // 19
    (0, 0, Act::None), // 20
    (0, 0, Act::None), // 21
    (0, 0, Act::None), // 22
    (0, 0, Act::None), // 23
    (0, 0, Act::None), // 24
    (0, 0, Act::None), // 25
    (0x78, 0x10, Act::QuickLoad), // 26
    (0x78, 0x04, Act::QuickSave), // 27
    (0, 0, Act::None), // 28
    (0, 0, Act::None), // 29
    (0x76, 0x04, Act::DiskNext(0)), // 30
    (0x75, 0x08, Act::AudioRec), // 31
    (0x2C, 0x00, Act::Screenshot), // 32
    (0x76, 0x00, Act::Disks), // 33
    (0, 0, Act::None), // 34
    (0x77, 0x00, Act::TapeWin), // 35
    (0, 0, Act::None), // 36
    (0, 0, Act::None), // 37
    (0, 0, Act::None), // 38
    (0, 0, Act::None), // 39
    (0, 0, Act::None), // 40
    (0x7B, 0x00, Act::PropsMix), // 41
    (0, 0, Act::None), // 42
    (0, 0, Act::None), // 43
    (0, 0, Act::None), // 44
    (0, 0, Act::None), // 45
    (0, 0, Act::None), // 46
    (0x7A, 0x04, Act::IconsToggle), // 47
    (0x71, 0x08, Act::ResetCtrl), // 48
    (0, 0, Act::None), // 49
    (0, 0, Act::None), // 50
    (0, 0, Act::None), // 51
    (0, 0, Act::None), // 52
    (0, 0, Act::None), // 53
    (0, 0, Act::None), // 54
    (0x76, 0x20, Act::PrnEnd), // 55
    (0, 0, Act::None), // 56
    (0, 0, Act::None), // 57
    (0, 0, Act::None), // 58
    (0, 0, Act::None), // 59
    (0, 0, Act::None), // 60
    (0, 0, Act::None), // 61
    (0, 0, Act::None), // 62
    (0x76, 0x08, Act::SprToggle), // 63
    (0, 0, Act::None), // 64
    (0x78, 0x20, Act::Stereo), // 65 (RAlt+F9, 전엔 RAlt+F12)
    (0x78, 0x00, Act::MidiFront), // 66 (9.0.23 에는 빈 칸 — MIDI 전면창, F9)
    (0x77, 0x04, Act::TapeCard), // 67 (작은 데이터 레코더, LCtrl+F8)
    (0, 0, Act::None), // 68
    (0x2C, 0x01, Act::VidRec), // 69
    (0x7A, 0x00, Act::DiskCopy), // 70
    (0x75, 0x20, Act::PrnRaw), // 71
    (0x7B, 0x04, Act::MidiMix), // 72
    (0x76, 0x10, Act::DiskNext(1)), // 73
    (0x56, 0x0A, Act::SysView), // 74
];

/// 지금 단축키 표의 판 (`ShortcutsVer`) — 기본 키를 바꾸면 올리고 [`Shortcuts::apply_versions`] 에 한 단계를 더한다
pub const SC_VER: i32 = 6005;

/// 3.2.8 까지의 INI `Shortcuts` 가 담던 앞 칸 수 ([`Shortcuts::load_old`])
const OLD_SLOTS: usize = 46;

/// 칸 수
pub const N: usize = DEF.len();

/// INI `Shortcuts2` 글 길이 (칸마다 4글자)
pub const HEX_LEN: usize = N * 4;

/// 단축키 글 파일 (9.0.23 `SC_FILE` = `0:\Keyboard Config\X86MSX.shortcuts`, 사람이 읽고 고칠 수 있는 글) — 펌웨어로 읽을 때 경로
pub const FW_FILE: &str = "\\Keyboard Config\\X86MSX.shortcuts";
/// 단축키 글 파일을 읽는 한도 (9.0.23 `sc_file_load` 의 버퍼 `SC_MAX * 160` 에서 끝 0 자리를 뺀 것)
pub const FILE_MAX: usize = 128 * 160 - 1;

/// 프리셋 수 (기본 · 게임 안전 · 키 최소)
pub const PRESETS: usize = 3;

/// 지금 단축키 표 (칸마다 가상 키·수식 키; 동작은 [`DEF`] 와 같은 순서)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcuts {
    pub tab: [(u8, u8); N],
}

impl Default for Shortcuts {
    fn default() -> Self {
        Self::new()
    }
}

impl Shortcuts {
    /// R 의 기본 표 ([`DEF`])
    pub const fn new() -> Self {
        let mut tab = [(0u8, 0u8); N];
        let mut i = 0;
        while i < N {
            tab[i] = (DEF[i].0, DEF[i].1);
            i += 1;
        }
        Self { tab }
    }

    /// 프리셋 `n` 의 표 (0 기본 · 1 게임 안전 · 2 키 최소). 모르는 번호는 기본
    pub fn preset(n: usize) -> Self {
        let mut s = Self::new();
        for i in 0..N {
            let a = DEF[i].2;
            match n {
                // 리셋 계열은 Ctrl+Shift 조합으로 (실수로 누르기 어렵게)
                1 => match a {
                    Act::HardReset => s.tab[i] = (0x71, 0x05),
                    Act::SoftReset => s.tab[i] = (0x72, 0x05),
                    Act::FullReset => s.tab[i] = (0x2E, 0x15),
                    Act::ResetCtrl => s.tab[i] = (0x73, 0x05),
                    _ => {}
                },
                // 메뉴·일시 정지·빠른 저장/불러오기만 남김
                2 if !matches!(a, Act::Menu | Act::RunPause | Act::QuickLoad | Act::QuickSave) => {
                    s.tab[i] = (0, 0);
                }
                _ => {}
            }
        }
        s
    }

    /// 지금 표가 어느 프리셋과 같은가 (아니면 `None` = 사용자 설정)
    pub fn preset_of(&self) -> Option<usize> {
        (0..PRESETS).find(|&n| *self == Self::preset(n))
    }

    /// 가상 키 `vk` 와 지금 눌린 수식 키 `mods` 에 걸린 동작 (9.0.23 `find_shortcut` — 앞 칸 먼저)
    pub fn find(&self, vk: u8, mods: u8) -> Act {
        if vk == 0 {
            return Act::None;
        }
        for (i, &(v, m)) in self.tab.iter().enumerate() {
            if v == vk && m == mods {
                return DEF[i].2;
            }
        }
        Act::None
    }

    /// 이 동작에 걸린 첫 키 (메뉴 줄 오른쪽에 보일 키 이름용). 키가 없으면 `None` (9.0.23 `menu_keys_for`)
    pub fn key_of(&self, a: Act) -> Option<(u8, u8)> {
        if a == Act::None {
            return None;
        }
        self.tab
            .iter()
            .enumerate()
            .find(|&(i, &(v, _))| v != 0 && DEF[i].2 == a)
            .map(|(_, &k)| k)
    }

    /// 기본값과 다른 칸이 있나 (바뀐 것만 INI 에 저장하려는 쪽이 본다)
    pub fn changed(&self) -> bool {
        *self != Self::new()
    }

    /// INI `Shortcuts2` 글로 (9.0.23 `sc_save`: 칸마다 vk·mods 를 대문자 16진 2글자씩). 돌려줌 = 쓴 글자 수(`HEX_LEN`)
    pub fn to_hex(&self, out: &mut [u8; HEX_LEN]) -> usize {
        const HX: &[u8; 16] = b"0123456789ABCDEF";
        for (i, &(v, m)) in self.tab.iter().enumerate() {
            out[i * 4] = HX[usize::from(v >> 4)];
            out[i * 4 + 1] = HX[usize::from(v & 15)];
            out[i * 4 + 2] = HX[usize::from(m >> 4)];
            out[i * 4 + 3] = HX[usize::from(m & 15)];
        }
        HEX_LEN
    }

    /// INI `Shortcuts2` 글을 읽는다 (9.0.23 `sc_load_n`): 길이가 4 의 배수이고 16진 글자만이면 앞 칸부터 채우고(칸이 모자라거나 남아도 됨)
    /// [`Shortcuts::migrate`] 를 한다. 아니면 `false`(표 그대로)
    pub fn load_hex(&mut self, v: &str) -> bool {
        self.load_n(v, N)
    }

    /// 9.0.23 `sc_load_n(v, limit)`: 앞 `limit` 칸까지만 채운 뒤 `sc_migrate`
    fn load_n(&mut self, v: &str, limit: usize) -> bool {
        let b = v.as_bytes();
        if !b.len().is_multiple_of(4) || !b.iter().all(u8::is_ascii_hexdigit) {
            return false;
        }
        let hx = |c: u8| (c as char).to_digit(16).unwrap_or(0) as u8;
        for (i, q) in b.chunks(4).take(limit.min(N)).enumerate() {
            self.tab[i] = (hx(q[0]) << 4 | hx(q[1]), hx(q[2]) << 4 | hx(q[3]));
        }
        self.migrate();
        true
    }

    /// 3.2.8 까지의 INI `Shortcuts` (9.0.23 `sc_load_old`): 3.2.x 에서 붙은 칸은 그대로 두고 앞 칸만 읽는다.
    /// 같은 파일에서 `Shortcuts2` 를 먼저 읽었으면 부르는 쪽이 부르지 않는다(`sc_new_seen`)
    pub fn load_old(&mut self, v: &str) -> bool {
        self.load_n(v, OLD_SLOTS)
    }

    /// 9.0.23 `sc_migrate` (읽은 뒤마다): 옛 음량 키(RAlt+F7·F8·↑·↓)를 LAlt+↑/↓ 로, 빈 칸(`A_NONE`)의 키는 지움,
    /// LAlt+↑/↓ 는 음량만 (다른 동작에 들어간 것은 지움)
    pub fn migrate(&mut self) {
        for (i, t) in self.tab.iter_mut().enumerate() {
            let (vk, md) = *t;
            let old = md == 0x20 && matches!(vk, 0x76 | 0x77 | 0x26 | 0x28);
            match DEF[i].2 {
                Act::VolUp if old => *t = (0x26, 0x10),
                Act::VolDown if old => *t = (0x28, 0x10),
                Act::None => *t = (0, 0),
                _ => {}
            }
        }
        for (i, t) in self.tab.iter_mut().enumerate() {
            if !matches!(DEF[i].2, Act::VolUp | Act::VolDown)
                && t.1 == 0x10
                && matches!(t.0, 0x26 | 0x28)
            {
                *t = (0, 0);
            }
        }
    }

    /// 칸 `i` 에 기본 키를 다시 넣는다
    fn reset_slot(&mut self, i: usize) {
        self.tab[i] = (DEF[i].0, DEF[i].1);
    }

    /// `moved` 칸의 키와 같은 조합을 쓰던 다른 칸은 비운다 (9.0.23 `sc_move_*`·`sc_apply_list` 의 뒷부분)
    fn clear_clashes(&mut self, moved: &[bool; N]) {
        for i in 0..N {
            if moved[i] || self.tab[i].0 == 0 {
                continue;
            }
            if (0..N).any(|j| moved[j] && self.tab[j] == self.tab[i]) {
                self.tab[i] = (0, 0);
            }
        }
    }

    /// 9.0.23 `sc_apply_list`: 목록의 동작만 기본 키로 맞추고, 그 키와 겹치던 다른 칸의 키만 지운다
    fn apply_list(&mut self, acts: &[Act]) {
        let mut mine = [false; N];
        for i in 0..N {
            if acts.contains(&DEF[i].2) {
                self.reset_slot(i);
                mine[i] = true;
            }
        }
        self.clear_clashes(&mine);
    }

    /// 켤 때 저장된 단축키 판(`ShortcutsVer`)에 따라 한 번씩: 그 판 뒤에 기본 키를 바꾼 동작만 새 키로 (겹치는 다른 칸은 비움,
    /// 사용자가 바꾼 나머지 키는 그대로), 쓰지 않게 된 칸의 키는 지움. 돌려줌 = 옮긴 뒤의 판 번호
    pub fn apply_versions(&mut self, ver: i32) -> i32 {
        if ver < 6000 {
            self.apply_list(&[
                Act::Slots,
                Act::Disks,
                Act::TapeWin,
                Act::DiskNext(0),
                Act::DiskNext(1),
                Act::TurboHold,
                Act::QuickSave,
                Act::QuickLoad,
            ]);
        }
        if ver < 6001 {
            self.apply_list(&[Act::SpeedNormal]);
        }
        if ver < 6002 {
            self.apply_list(&[Act::MidiFront]);
        }
        if ver < 6003 {
            // MIDI 전면창 F9 · 터보 LShift+F12 · 보통 속도 RShift+F12 · 스테레오 RAlt+F9 (차례가 중요: 전면창이 F9 를 먼저 차지하고 터보가 옮겨 감)
            self.apply_list(&[Act::MidiFront, Act::TurboHold, Act::SpeedNormal, Act::Stereo]);
        }
        if ver < 6004 {
            self.apply_list(&[Act::Inspect]);
        }
        if ver < 6005 {
            self.apply_list(&[Act::TapeCard]);
        }
        self.migrate();
        ver.max(SC_VER)
    }

    /// 단축키 글 파일 `Keyboard Config\X86MSX.shortcuts` 를 따른다 (9.0.23 `sc_file_load`): 한 줄에 `SC번호=키 조합   ; 동작 이름`,
    /// 빈 값 = 지움, 빈 칸(`A_NONE`) 번호·읽지 못한 조합은 건너뜀. 끝에 [`Shortcuts::migrate`]. 돌려줌 = 받아들인 줄 수
    pub fn load_file(&mut self, text: &[u8]) -> usize {
        let text = text.split(|&c| c == 0).next().unwrap_or(&[]); // C 글은 0 에서 끝남
        let mut got = 0;
        for line in text.split(|&c| c == b'\n') {
            let Some(rest) = line
                .strip_prefix(b"SC")
                .filter(|r| r.first().is_some_and(u8::is_ascii_digit))
            else {
                continue;
            };
            let nd = rest.iter().take_while(|c| c.is_ascii_digit()).count();
            let i = rest[..nd].iter().fold(0usize, |a, &c| {
                a.saturating_mul(10).saturating_add(usize::from(c - b'0'))
            });
            let Some(q) = rest[nd..].strip_prefix(b"=") else {
                continue;
            };
            if i >= N || DEF[i].2 == Act::None {
                continue;
            }
            let mut k = q
                .iter()
                .take_while(|&&c| c != b';' && c != b'\r')
                .count()
                .min(47);
            while k > 0 && q[k - 1] == b' ' {
                k -= 1;
            }
            let v = &q[..k];
            if v.is_empty() {
                self.tab[i] = (0, 0);
                got += 1;
            } else if let Some(c) = parse_combo_9023(v) {
                self.tab[i] = c;
                got += 1;
            }
        }
        self.migrate();
        got
    }

    /// 칸 `i` 에 키를 붙인다 (9.0.23 편집기 `sced_key`): 같은 조합을 쓰는 다른 칸을 앞에서부터 보며, 빈 칸(`A_NONE`)이면 그 키를 말없이 지우고,
    /// 실제 동작 칸이면 거기서 멈추고 아무것도 붙이지 않은 채 `Err(그 칸)` — 부르는 쪽이 "이미 쓰는 키"(`S_ASK_USED`)로 묻고 예면 [`Shortcuts::take`].
    /// `vk` 0 = 칸 비우기 (묻지 않음)
    pub fn set(&mut self, i: usize, vk: u8, mods: u8) -> Result<(), usize> {
        if i >= N {
            return Ok(());
        }
        if vk != 0 {
            for j in 0..N {
                if j != i && self.tab[j] == (vk, mods) {
                    if DEF[j].2 == Act::None {
                        self.tab[j].0 = 0;
                        continue;
                    }
                    return Err(j);
                }
            }
        }
        self.tab[i] = (vk, mods);
        Ok(())
    }

    /// [`Shortcuts::set`] 이 `Err(from)` 으로 물은 뒤 "예" (9.0.23 `sced_key` 의 `sced_ask`): `from` 칸의 키를 빼고 `i` 칸에 붙인다
    pub fn take(&mut self, from: usize, i: usize, vk: u8, mods: u8) {
        if from < N {
            self.tab[from].0 = 0;
        }
        if i < N {
            self.tab[i] = (vk, mods);
        }
    }
}

/// 가상 키 이름 (9.0.23 `vk_name` 그대로 — 대조 점검 52번): F1~F12, 글자·숫자, 방향(↑↓←→)·편집 키 … 모르는 키는 `VK nnn`(10진)
pub fn vk_name(vk: u8, out: &mut [u8; 12]) -> usize {
    let n = vk_name_9023(vk, out);
    if n > 0 {
        return n;
    }
    out[..3].copy_from_slice(b"VK ");
    let mut k = 3;
    let mut started = false;
    for d in [100u8, 10, 1] {
        let c = vk / d % 10;
        if c != 0 || started || d == 1 {
            out[k] = b'0' + c;
            k += 1;
            started = true;
        }
    }
    k
}

/// 9.0.23 `vk_name` 의 이름 있는 키 — 9.0.23 이 `VK nnn` 으로 쓰는 키(단축키 글 파일에서 이름으로는 못 찾음)는 0 바이트
fn vk_name_9023(vk: u8, out: &mut [u8; 12]) -> usize {
    let put = |out: &mut [u8; 12], s: &[u8]| {
        out[..s.len()].copy_from_slice(s);
        s.len()
    };
    match vk {
        0x70..=0x78 => put(out, &[b'F', b'1' + (vk - 0x70)]),
        0x79..=0x7B => put(out, &[b'F', b'1', b'0' + (vk - 0x79)]),
        b'0'..=b'9' | b'A'..=b'Z' => put(out, &[vk]),
        0x13 | 0x03 => put(out, b"Pause"), // 0x03 = Ctrl+Pause(Break) 도 "Pause"
        0x91 => put(out, b"Scroll Lock"),
        0x2C => put(out, b"PrtSc"),
        0x0D => put(out, b"Enter"),
        0x5D => put(out, b"Menu"),
        0x26 => put(out, "↑".as_bytes()),
        0x28 => put(out, "↓".as_bytes()),
        0x25 => put(out, "←".as_bytes()),
        0x27 => put(out, "→".as_bytes()),
        0x20 => put(out, b"Space"),
        0x2D => put(out, b"Ins"),
        0x2E => put(out, b"Del"),
        0x24 => put(out, b"Home"),
        0x23 => put(out, b"End"),
        0x21 => put(out, b"PgUp"),
        0x22 => put(out, b"PgDn"),
        0xBD => put(out, b"-"),
        0xBB => put(out, b"+"),
        _ => 0,
    }
}

/// `LCtrl+LShift+F7` → (가상 키, 수식 키) (9.0.23 `sc_parse_combo`): 마지막 조각이 키(`+` 하나면 그 자체가 키), 앞 조각은 수식 키 이름.
/// 키는 가상 키 1 부터 차례로 [`vk_name_9023`] 과 견줘 처음 맞는 것 — 9.0.23 처럼 `Pause` 는 0x03 이 된다. 못 읽으면 `None`
fn parse_combo_9023(s: &[u8]) -> Option<(u8, u8)> {
    const MB: [(u8, &[u8]); 6] = [
        (0x04, b"LCtrl"),
        (0x08, b"RCtrl"),
        (0x10, b"LAlt"),
        (0x20, b"RAlt"),
        (0x01, b"LShift"),
        (0x02, b"RShift"),
    ];
    let mut md = 0u8;
    let mut s = s;
    loop {
        let l = s.iter().position(|&c| c == b'+').unwrap_or(s.len());
        if l >= s.len() || l + 1 >= s.len() {
            break;
        }
        let bit = MB.iter().find(|m| m.1 == &s[..l]).map(|m| m.0)?;
        md |= bit;
        s = &s[l + 1..];
    }
    let mut t = [0u8; 12];
    (1..=255u8)
        .find(|&v| {
            let n = vk_name_9023(v, &mut t);
            n > 0 && &t[..n] == s
        })
        .map(|v| (v, md))
}

/// "LCtrl+RShift+F9" 꼴 이름 (9.0.23 `combo_name`). 키가 없으면 0 바이트
pub fn combo_name(vk: u8, mods: u8, out: &mut [u8; 40]) -> usize {
    combo_name_cap(vk, mods, out, 40)
}

/// [`combo_name`] 을 `cap` 바이트까지만 (9.0.23 은 부르는 쪽 칸 크기 − 1 에서 자름: 메뉴 오른쪽 키 = 칸 40, 단축키 글 파일 = 칸 48 → 47).
/// `out` 은 `cap` 이상이어야 한다
fn combo_name_cap(vk: u8, mods: u8, out: &mut [u8], cap: usize) -> usize {
    let mut n = 0;
    if vk == 0 {
        return 0;
    }
    for (bit, name) in [
        (0x04u8, "LCtrl"),
        (0x08, "RCtrl"),
        (0x10, "LAlt"),
        (0x20, "RAlt"),
        (0x01, "LShift"),
        (0x02, "RShift"),
    ] {
        if mods & bit != 0 {
            out[n..n + name.len()].copy_from_slice(name.as_bytes());
            n += name.len();
            out[n] = b'+';
            n += 1;
        }
    }
    let mut t = [0u8; 12];
    let k = vk_name(vk, &mut t).min(cap - n); // 수식 키 여섯 + "Scroll Lock" 이면 40 을 넘음: 자름 (9.0.23 str_append 도 한도에서 자름)
    out[n..n + k].copy_from_slice(&t[..k]);
    n + k
}

/// 단축키 글 파일을 쓸 때 경로 (9.0.23 `SC_FILE` = `0:\Keyboard Config\X86MSX.shortcuts`, `Vol::save` 의 `/` 구분)
pub const SAVE_PATH: &str = "Keyboard Config/X86MSX.shortcuts";
/// 단축키 글 파일 글 칸 (9.0.23 `sc_file_save` 의 `SC_MAX * 160`)
pub const FILE_TEXT_MAX: usize = 128 * 160;
/// 동작 이름 칸 (9.0.23 `sc_file_text` 의 `an[96]`)
pub const NAME_MAX: usize = 96;

/// 한도(끝 0 자리 하나 빼고)까지만 담는 글 칸 — 9.0.23 `copy_str`·`str_append` 처럼 넘치면 글자 경계에서 자름
struct Buf<'a> {
    b: &'a mut [u8],
    n: usize,
}

impl<'a> Buf<'a> {
    fn new(b: &'a mut [u8]) -> Self {
        Self { b, n: 0 }
    }
    fn push(&mut self, s: &str) {
        let room = self.b.len().saturating_sub(1).saturating_sub(self.n);
        let mut k = s.len().min(room);
        while k > 0 && !s.is_char_boundary(k) {
            k -= 1;
        }
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
    }
    fn text(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

/// 언어 `l` 로 본 메뉴 줄 글 (줄 글이 번역 문구가 아니면 그대로)
fn label_in(lb: crate::menubar::Label, l: u8) -> &'static str {
    match lb {
        crate::menubar::Label::S(s) => crate::lang::tr_in(s, l),
        crate::menubar::Label::Text(t) => t,
    }
}

/// 메뉴에서 동작 이름 찾기: 하위 메뉴면 "위 메뉴 - 항목" (9.0.23 `menu_label_of`). 특수 카트리지·최근 파일 메뉴(켤 때 만드는 줄)에는 단축키 동작이 없어 건너뜀
fn menu_label_of(m: crate::menubar::Menu, a: Act, l: u8, out: &mut Buf) -> bool {
    use crate::menubar::{Item, MAX_ITEMS, Menu};
    let mut items = [Item::Sep; MAX_ITEMS];
    let n = crate::menubar::items(m, &mut items);
    for it in &items[..n] {
        match *it {
            Item::Act(lb, x) if x == a => {
                out.push(label_in(lb, l));
                return true;
            }
            Item::Sub(lb, sm) if !matches!(sm, Menu::Special(..) | Menu::Recent(_)) => {
                let mut tb = [0u8; NAME_MAX];
                let mut t = Buf::new(&mut tb);
                if menu_label_of(sm, a, l, &mut t) {
                    out.push(label_in(lb, l));
                    out.push(" - ");
                    out.push(t.text());
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// 동작 이름 (9.0.23 `action_name`): 먼저 고정 표(메뉴에 줄이 없거나 글이 다른 것), 아니면 메뉴 막대 다섯 메뉴에서 찾고, 끝의 "..." 는 뺀다. 언어 `l`. 돌려줌 = 글자 수
pub fn action_name_in(a: Act, l: u8, out: &mut [u8; NAME_MAX]) -> usize {
    use crate::lang::{S, tr_in};
    let fixed: [(Act, S); 23] = [
        (Act::PropsMidi, S::MbMidi),
        (Act::MidiMix, S::MbMidiMixerMenu),
        (Act::PropsVideo, S::MbVideo),
        (Act::PropsEffects, S::MbEffects),
        // 옵션 메뉴 글을 바꿨어도(속성·언어·글꼴) 단축키 이름은 그대로
        (Act::PropsEmu, S::MbEmulation),
        (Act::LangWin, S::MbLanguage),
        // 메뉴에서는 뺐지만 단축키 이름은 그대로 (9.0.23 기준 도구 결과와 같게)
        (Act::PropsMix, S::MbMixerMenu),
        (Act::StateSave, S::MbCpuSave),
        (Act::StateLoad, S::MbCpuLoad),
        (Act::Menu, S::ScMenu),
        (Act::VolUp, S::MbVolUp),
        (Act::VolDown, S::MbVolDown),
        (Act::Mute, S::MbMute),
        (Act::TurboHold, S::ScTurbo),
        (Act::SpeedNormal, S::MbSpeedNormal),
        (Act::SpeedUp, S::MbSpeedUp),
        (Act::SpeedDown, S::MbSpeedDown),
        (Act::SpeedMax, S::PrSpeedMax),
        (Act::PanaFront, S::ScPanaFront),
        (Act::IconsToggle, S::MbIconsMenu),
        (Act::LangMenu, S::MbLanguage),
        (Act::SprToggle, S::MbSprShow),
        (Act::Stereo, S::MbStereo),
    ];
    let mut b = Buf::new(out);
    // F6·F7·F8 은 창을 여는 키: 메뉴 글(카트리지·디스크·카세트)만으로는 무엇인지 몰라 "창" 을 붙인 이름
    let win = match a {
        Act::Slots => Some(["카트리지 슬롯 창", "Cartridge slot window", "カートリッジスロット画面"]),
        Act::Disks => Some(["디스크 창", "Disk window", "ディスク画面"]),
        Act::TapeWin => Some(["카세트 창", "Cassette window", "カセット画面"]),
        Act::TapeCard => Some(["카세트 재생 창", "Cassette player", "カセット再生画面"]),
        Act::MidiFront => Some(["MIDI 전면창", "MIDI front panel", "MIDI フロントパネル"]),
        Act::Inspect => Some(["들여다보기 창", "Inspector window", "のぞき見画面"]),
        _ => None,
    };
    if let Some(w) = win {
        b.push(w[usize::from(l).min(2)]);
        return b.n;
    }
    if let Some(&(_, s)) = fixed.iter().find(|f| f.0 == a) {
        b.push(tr_in(s, l).trim_end_matches("..."));
        return b.n;
    }
    let mut found = false;
    for m in crate::menubar::BAR {
        if menu_label_of(m, a, l, &mut b) {
            found = true;
            break;
        }
    }
    if !found {
        b.push("#");
    }
    while b.n > 0 && b.b[b.n - 1] == b'.' {
        b.n -= 1;
    }
    b.n
}

/// 9.0.23 `sc_sum`: 단축키 글 파일 글의 FNV-1a (바뀌었나 보는 값)
pub fn text_sum(t: &[u8]) -> u32 {
    t.iter().fold(2_166_136_261u32, |h, &c| {
        (h ^ u32::from(c)).wrapping_mul(16_777_619)
    })
}

impl Shortcuts {
    /// 단축키 글 파일 글을 언어 `l` 로 `out` 에 만든다 (9.0.23 `sc_file_text`): 머리말 한 줄, 그다음 빈 칸이 아닌 칸마다
    /// `SC번호(두 자리 이상)=키 조합   ; 동작 이름` (줄 끝 CRLF). 키가 없으면 `=` 뒤가 비어 있다. 자리가 모자라면 `None`
    pub fn file_text_in(&self, l: u8, out: &mut [u8]) -> Option<usize> {
        let mut n = 0usize;
        let mut put = |s: &[u8], n: &mut usize| -> Option<()> {
            out.get_mut(*n..*n + s.len())?.copy_from_slice(s);
            *n += s.len();
            Some(())
        };
        put(b"; X86MSX shortcuts. SCnn=Key (LCtrl RCtrl LAlt RAlt LShift RShift + F1..F12, A..Z, 0..9, Pause, PrtSc, Enter, Space, ...). Empty = none\r\n", &mut n)?;
        for (i, d) in DEF.iter().enumerate() {
            if d.2 == Act::None {
                continue;
            }
            put(b"SC", &mut n)?;
            put(&[b'0' + (i / 10 % 10) as u8, b'0' + (i % 10) as u8], &mut n)?;
            put(b"=", &mut n)?;
            let (vk, md) = self.tab[i];
            if vk != 0 {
                let mut c = [0u8; 48]; // 9.0.23 `char c[48]`: 47 바이트까지
                let k = combo_name_cap(vk, md, &mut c, 47);
                put(&c[..k], &mut n)?;
            }
            let mut an = [0u8; NAME_MAX];
            let k = action_name_in(d.2, l, &mut an);
            put(b"   ; ", &mut n)?;
            put(&an[..k], &mut n)?;
            put(b"\r\n", &mut n)?;
        }
        Some(n)
    }

    /// [`Shortcuts::file_text_in`] 을 지금 언어로
    pub fn file_text(&self, out: &mut [u8]) -> Option<usize> {
        self.file_text_in(crate::lang::get(), out)
    }
}


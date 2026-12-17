// made in Kim.T.W. 수정일 : 2026-12-08
//! 조이스틱 입력 — 9.0.23 `kernel/fe.c` 의 `joy_mode`·`joy_keys`·`update_joystick`·`joy_save`·`joy_load` 와 같은 규칙.
//!
//! MSX 조이스틱 포트 둘(A·B)마다 연결 방식을 고른다 (9.0.23 설정 키 `Joy1`·`Joy2`):
//! 0 없음 · 1 키보드(위·아래·왼쪽·오른쪽·단추 A·B 에 PC 키를 지정, `Joy1Keys`·`Joy2Keys`) · 2 USB 게임패드 첫째 · 3 USB 게임패드 둘째.
//! 패드는 [`usb_host::hidpad`] 가 `PAD_*` 비트로 풀어 주고, 아래 비트 0~5 가 포트 값이 된다.
//! Start(비트 6)를 새로 누르면 메뉴 열기·닫기, Select(비트 7)를 새로 누르면 일시 정지 — 포트 값에는 안 들어간다.
//!
//! 순수한 계산만 한다(펌웨어·하드웨어 접근 없음) — 호스트에서 시험한다.

/// 포트별 기본 키 (9.0.23 `joy_keys` 초기값): 포트 1 = 방향키·스페이스·M, 포트 2 = W S A D G H. 스캔 코드(세트 1, E0 붙은 키는 +0x80).
pub const DEFAULT_KEYS: [[u8; 6]; 2] = [
    [0xC8, 0xD0, 0xCB, 0xCD, 0x39, 0x32],
    [0x11, 0x1F, 0x1E, 0x20, 0x22, 0x23],
];

/// 포트 연결 방식 (9.0.23 `joy_mode`)
pub const MODE_NONE: u8 = 0;
pub const MODE_KEYS: u8 = 1;
pub const MODE_PAD1: u8 = 2;
pub const MODE_PAD2: u8 = 3;

/// 조이스틱 설정과 상태
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Joy {
    /// 포트마다 연결 방식 (`MODE_*`)
    pub mode: [u8; 2],
    /// 포트마다 키보드 조이스틱 키 [위, 아래, 왼쪽, 오른쪽, 단추 A, 단추 B]
    pub keys: [[u8; 6]; 2],
    /// 패드의 지난 상태(Start·Select 새로 누름 찾기)
    prev: [u8; 2],
}

/// 한 프레임 처리 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct JoyOut {
    /// MSX 포트 값 (위 · 아래 · 왼쪽 · 오른쪽 · A · B = 비트 0~5)
    pub port: [u8; 2],
    /// Start 새로 누름 (메뉴 열기·닫기)
    pub start: bool,
    /// Select 새로 누름 (일시 정지)
    pub select: bool,
}

impl Joy {
    /// 설정 파일에 없을 때의 처음 값: 포트 1 = USB 게임패드 첫째, 포트 2 = 없음 (9.0.23 은 둘 다 없음 — R 은 패드를 꽂으면 바로 되게)
    pub const fn new() -> Self {
        Self {
            mode: [MODE_PAD1, MODE_NONE],
            keys: DEFAULT_KEYS,
            prev: [0; 2],
        }
    }

    /// 포트 `p` 가 쓰는 패드 번호 (0 = 첫째, 1 = 둘째). 패드 방식이 아니면 `None`.
    pub fn pad_of(&self, p: usize) -> Option<usize> {
        let m = *self.mode.get(p)?;
        (m >= MODE_PAD1).then(|| usize::from(m - MODE_PAD1))
    }

    /// 프레임마다 (9.0.23 `update_joystick`). `key_down` = PC 키가 눌려 있는가(스캔 코드 인덱스), `pad(n)` = n 번째 패드의 지금 `PAD_*` 비트(없으면 `None`),
    /// `ui` = 메뉴·창이 떠 있음(떠 있으면 포트 값은 0 이고, 패드 Start 만 처리). `diag` = 진단 조이스틱 시험 중(Start·Select 를 표시만).
    pub fn frame(
        &mut self,
        key_down: &[bool; 256],
        pad: impl Fn(usize) -> Option<u8>,
        ui: bool,
        diag: bool,
    ) -> JoyOut {
        let mut out = JoyOut::default();
        for p in 0..2 {
            let mut j = 0u8;
            if self.mode[p] == MODE_KEYS {
                for (k, &key) in self.keys[p].iter().enumerate() {
                    if key != 0 && key_down[usize::from(key)] {
                        j |= 1 << k;
                    }
                }
            }
            if let Some(n) = self.pad_of(p) {
                // 9.0.23 은 `b > 0` 일 때만 값을 쓴다 (아무것도 안 누르면 0 이라 같은 결과)
                match pad(n) {
                    Some(b) if b != 0 => {
                        j = b & 0x3F;
                        let press = b & !self.prev[p];
                        if !diag {
                            out.start |= press & PAD_START != 0;
                            out.select |= press & PAD_SELECT != 0;
                        }
                        self.prev[p] = b;
                    }
                    _ => self.prev[p] = 0,
                }
            }
            out.port[p] = if self.mode[p] != MODE_NONE && !ui {
                j
            } else {
                0
            };
        }
        out
    }

    /// 설정 파일 `Joy<n>Keys` 값 (키 6 개 × 16진 2 자리 = 12 글자)
    pub fn keys_text(&self, p: usize) -> [u8; 12] {
        const HX: &[u8; 16] = b"0123456789ABCDEF";
        let mut t = [0u8; 12];
        for k in 0..6 {
            let v = self.keys[p & 1][k];
            t[k * 2] = HX[usize::from(v >> 4)];
            t[k * 2 + 1] = HX[usize::from(v & 15)];
        }
        t
    }

    /// 설정 파일 `Joy<n>Keys` 값을 읽는다 (9.0.23 `joy_load`: 12 글자가 아니거나 16진이 아니면 그대로 둠). 읽었으면 `true`.
    pub fn load_keys(&mut self, p: usize, v: &str) -> bool {
        match parse_keys(v) {
            Some(k) => {
                self.keys[p & 1] = k;
                true
            }
            None => false,
        }
    }
}

impl Default for Joy {
    fn default() -> Self {
        Self::new()
    }
}

use usb_host::hidpad::{PAD_SELECT, PAD_START};

fn hexd(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// `Joy<n>Keys` 값 해석: 정확히 12 글자 16진 (앞뒤 공백은 9.0.23 도 못 거름 — 줄 읽기 쪽에서 이미 잘라 준다)
pub fn parse_keys(v: &str) -> Option<[u8; 6]> {
    let b = v.as_bytes();
    if b.len() != 12 {
        return None;
    }
    let mut k = [0u8; 6];
    for (i, slot) in k.iter_mut().enumerate() {
        *slot = hexd(b[i * 2])? << 4 | hexd(b[i * 2 + 1])?;
    }
    Some(k)
}

/// 스캔 코드의 표시 이름 (9.0.23 `scan_name` — 조이스틱 키 표시). 모르는 키는 `0xNN`.
pub fn scan_name(key: u8, out: &mut [u8; 12]) -> usize {
    const ASC: &[u8; 0x40] = b"\0\x001234567890\0\0\0\0QWERTYUIOP\0\0\0\0ASDFGHJKL\0\0\0\0\0ZXCVBNM\0\0\0\0\0\0\0\0\0\0\0\0\0";
    let name: &[u8] = if key < 0x40 && ASC[usize::from(key)] != 0 {
        &ASC[usize::from(key)..=usize::from(key)]
    } else {
        match key {
            0x39 => b"Space",
            0x1C => b"Enter",
            0x0F => b"Tab",
            0x0E => b"Backspace",
            0x2A => b"LShift",
            0x36 => b"RShift",
            0x1D => b"LCtrl",
            0x38 => b"LAlt",
            0xC8 => b"Up",
            0xD0 => b"Down",
            0xCB => b"Left",
            0xCD => b"Right",
            0x9D => b"RCtrl",
            0xB8 => b"RAlt",
            0xD2 => b"Insert",
            0xD3 => b"Delete",
            0xC7 => b"Home",
            0xCF => b"End",
            0xC9 => b"PageUp",
            0xD1 => b"PageDown",
            0x01 => b"Esc",
            0x0C => b"-",
            0x0D => b"=",
            0x1A => b"[",
            0x1B => b"]",
            0x27 => b";",
            0x28 => b"'",
            0x29 => b"`",
            0x2B => b"\\",
            0x33 => b",",
            0x34 => b".",
            0x35 => b"/",
            0 => b"-",
            _ => {
                const HX: &[u8; 16] = b"0123456789ABCDEF";
                out[0] = b'0';
                out[1] = b'x';
                out[2] = HX[usize::from(key >> 4)];
                out[3] = HX[usize::from(key & 15)];
                return 4;
            }
        }
    };
    let n = name.len().min(out.len());
    out[..n].copy_from_slice(&name[..n]);
    n
}


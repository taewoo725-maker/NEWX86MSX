// made in Kim.T.W. 수정일 : 2026-12-07
//! PC 키(스캔 코드 세트 1) → MSX 키 행렬 — 9.0.23 `kernel/keymap.c` 와 같은 표·같은 규칙 (S1b).
//!
//! 키 번호 = 스캔 코드 하위 7비트, E0 확장 키는 0x80 을 더함. 기호는 MSX 기종 키보드(일본식·국제·프랑스 …)에 맞춰 글자 기준으로.
//! 사용자 키 배치(키 편집기)는 아직 없다(S2).

use crate::kbdmaps::KBD_MAPS;

/// MSX 키 하나 (9.0.23 `MsxKey`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MsxKey {
    /// < 0 이면 대응 키 없음
    pub row: i8,
    pub bit: i8,
    /// −1 PC Shift 그대로, 0 강제 해제, 1 강제
    pub shift: i8,
    /// 함께 누를 MSX 키: 1 GRAPH, 2 CODE
    pub mods: i8,
}

pub const NONE: MsxKey = MsxKey {
    row: -1,
    bit: 0,
    shift: -1,
    mods: 0,
};
const fn k(row: i8, bit: i8) -> MsxKey {
    MsxKey {
        row,
        bit,
        shift: -1,
        mods: 0,
    }
}
const fn kn(row: i8, bit: i8) -> MsxKey {
    MsxKey {
        row,
        bit,
        shift: 0,
        mods: 0,
    }
}
const fn ks(row: i8, bit: i8) -> MsxKey {
    MsxKey {
        row,
        bit,
        shift: 1,
        mods: 0,
    }
}

/// PC 키보드 배열 (9.0.23 `KL_*`)
pub const KL_KR: u8 = 0;
pub const KL_JP: u8 = 2;
pub const KL_DE: u8 = 3;
pub const KL_FR: u8 = 4;
pub const KL_UK: u8 = 5;

/// MSX 기종 키보드 (9.0.23 `KBD_*` — BIOS 0x002C 아래 4비트와 같은 번호 + 러시아·아랍·폴란드)
pub const KBD_JP: u8 = 0;
pub const KBD_INT: u8 = 1;
pub const KBD_FR: u8 = 2;
pub const KBD_UK: u8 = 3;
pub const KBD_DE: u8 = 4;
pub const KBD_ES: u8 = 6;
pub const KBD_SE: u8 = 7;
pub const KBD_DK: u8 = 9;
pub const KBD_RU: u8 = 16;
pub const KBD_AR: u8 = 17;
pub const KBD_PL: u8 = 18;

fn kbd_index(k: u8) -> usize {
    match k {
        KBD_FR => 1,
        KBD_UK => 2,
        KBD_DE => 3,
        KBD_ES => 4,
        KBD_SE => 5,
        KBD_RU => 6,
        KBD_AR => 7,
        KBD_PL => 8,
        _ => 0,
    }
}

fn lower_eq(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .all(|(x, y)| x.to_ascii_lowercase() == y)
}

/// 기종 키보드 판별 (9.0.23 `keymap_detect`): config.ini `KeyLayout` 값과 BIOS 0x002C 바이트(모르면 `None`).
pub fn detect(kl: Option<&str>, b2c: Option<u8>) -> u8 {
    if let Some(kl) = kl {
        if lower_eq(kl, "russian") {
            return KBD_RU;
        }
        if lower_eq(kl, "arabic") {
            return KBD_AR;
        }
        if lower_eq(kl, "polish") {
            return KBD_PL;
        }
    }
    if let Some(b) = b2c {
        return match b & 15 {
            0 => KBD_JP,
            2 => KBD_FR,
            3 => KBD_UK,
            4 => KBD_DE,
            6 => KBD_ES,
            7 => KBD_SE,
            9 => KBD_DK,
            _ => KBD_INT,
        };
    }
    let Some(kl) = kl else { return KBD_JP };
    if lower_eq(kl, "german") {
        KBD_DE
    } else if lower_eq(kl, "french") {
        KBD_FR
    } else if lower_eq(kl, "spanish") {
        KBD_ES
    } else if lower_eq(kl, "swedish") {
        KBD_SE
    } else if lower_eq(kl, "european2") {
        KBD_UK
    } else if ["european", "brazilian", "estonian", "english"]
        .iter()
        .any(|s| lower_eq(kl, s))
    {
        KBD_INT
    } else {
        KBD_JP
    }
}

/// 일본식(대우 포함) MSX 의 글자 → 행<<4|열, SHIFT (9.0.23 `jp_map`)
static JP_MAP: [[u8; 2]; 95] = [
    [0x80, 0],
    [0x01, 1],
    [0x02, 1],
    [0x03, 1],
    [0x04, 1],
    [0x05, 1],
    [0x06, 1],
    [0x07, 1],
    [0x10, 1],
    [0x11, 1],
    [0x20, 1],
    [0x17, 1],
    [0x22, 0],
    [0x12, 0],
    [0x23, 0],
    [0x24, 0],
    [0x00, 0],
    [0x01, 0],
    [0x02, 0],
    [0x03, 0],
    [0x04, 0],
    [0x05, 0],
    [0x06, 0],
    [0x07, 0],
    [0x10, 0],
    [0x11, 0],
    [0x20, 0],
    [0x17, 0],
    [0x22, 1],
    [0x12, 1],
    [0x23, 1],
    [0x24, 1],
    [0x15, 0],
    [0x26, 1],
    [0x27, 1],
    [0x30, 1],
    [0x31, 1],
    [0x32, 1],
    [0x33, 1],
    [0x34, 1],
    [0x35, 1],
    [0x36, 1],
    [0x37, 1],
    [0x40, 1],
    [0x41, 1],
    [0x42, 1],
    [0x43, 1],
    [0x44, 1],
    [0x45, 1],
    [0x46, 1],
    [0x47, 1],
    [0x50, 1],
    [0x51, 1],
    [0x52, 1],
    [0x53, 1],
    [0x54, 1],
    [0x55, 1],
    [0x56, 1],
    [0x57, 1],
    [0x16, 0],
    [0x14, 0],
    [0x21, 0],
    [0x13, 0],
    [0x25, 1],
    [0x15, 1],
    [0x26, 0],
    [0x27, 0],
    [0x30, 0],
    [0x31, 0],
    [0x32, 0],
    [0x33, 0],
    [0x34, 0],
    [0x35, 0],
    [0x36, 0],
    [0x37, 0],
    [0x40, 0],
    [0x41, 0],
    [0x42, 0],
    [0x43, 0],
    [0x44, 0],
    [0x45, 0],
    [0x46, 0],
    [0x47, 0],
    [0x50, 0],
    [0x51, 0],
    [0x52, 0],
    [0x53, 0],
    [0x54, 0],
    [0x55, 0],
    [0x56, 0],
    [0x57, 0],
    [0x16, 1],
    [0x14, 1],
    [0x21, 1],
    [0x13, 1],
];

/// PC 키 → 글자 (Shift 안 누름 / 누름), 0 = 글자 없음 (9.0.23 `pc_us` 등)
type PcChars = [(u8, u8, u8)];
static PC_US: &PcChars = &[
    (0x02, b'1', b'!'),
    (0x03, b'2', b'@'),
    (0x04, b'3', b'#'),
    (0x05, b'4', b'$'),
    (0x06, b'5', b'%'),
    (0x07, b'6', b'^'),
    (0x08, b'7', b'&'),
    (0x09, b'8', b'*'),
    (0x0A, b'9', b'('),
    (0x0B, b'0', b')'),
    (0x0C, b'-', b'_'),
    (0x0D, b'=', b'+'),
    (0x1A, b'[', b'{'),
    (0x1B, b']', b'}'),
    (0x27, b';', b':'),
    (0x28, b'\'', b'"'),
    (0x29, b'`', b'~'),
    (0x2B, b'\\', b'|'),
    (0x33, b',', b'<'),
    (0x34, b'.', b'>'),
    (0x35, b'/', b'?'),
];
static PC_JP: &PcChars = &[
    (0x02, b'1', b'!'),
    (0x03, b'2', b'"'),
    (0x04, b'3', b'#'),
    (0x05, b'4', b'$'),
    (0x06, b'5', b'%'),
    (0x07, b'6', b'&'),
    (0x08, b'7', b'\''),
    (0x09, b'8', b'('),
    (0x0A, b'9', b')'),
    (0x0B, b'0', 0),
    (0x0C, b'-', b'='),
    (0x0D, b'^', b'~'),
    (0x7D, b'\\', b'|'),
    (0x1A, b'@', b'`'),
    (0x1B, b'[', b'{'),
    (0x27, b';', b'+'),
    (0x28, b':', b'*'),
    (0x2B, b']', b'}'),
    (0x33, b',', b'<'),
    (0x34, b'.', b'>'),
    (0x35, b'/', b'?'),
    (0x73, b'\\', b'_'),
];
static PC_UK: &PcChars = &[
    (0x02, b'1', b'!'),
    (0x03, b'2', b'"'),
    (0x04, b'3', 0),
    (0x05, b'4', b'$'),
    (0x06, b'5', b'%'),
    (0x07, b'6', b'^'),
    (0x08, b'7', b'&'),
    (0x09, b'8', b'*'),
    (0x0A, b'9', b'('),
    (0x0B, b'0', b')'),
    (0x0C, b'-', b'_'),
    (0x0D, b'=', b'+'),
    (0x1A, b'[', b'{'),
    (0x1B, b']', b'}'),
    (0x27, b';', b':'),
    (0x28, b'\'', b'@'),
    (0x29, b'`', 0),
    (0x2B, b'#', b'~'),
    (0x56, b'\\', b'|'),
    (0x33, b',', b'<'),
    (0x34, b'.', b'>'),
    (0x35, b'/', b'?'),
];
static PC_DE: &PcChars = &[
    (0x02, b'1', b'!'),
    (0x03, b'2', b'"'),
    (0x04, b'3', 0),
    (0x05, b'4', b'$'),
    (0x06, b'5', b'%'),
    (0x07, b'6', b'&'),
    (0x08, b'7', b'/'),
    (0x09, b'8', b'('),
    (0x0A, b'9', b')'),
    (0x0B, b'0', b'='),
    (0x0C, 0, b'?'),
    (0x0D, 0, b'`'),
    (0x1A, 0, 0),
    (0x1B, b'+', b'*'),
    (0x27, 0, 0),
    (0x28, 0, 0),
    (0x29, b'^', 0),
    (0x2B, b'#', b'\''),
    (0x56, b'<', b'>'),
    (0x33, b',', b';'),
    (0x34, b'.', b':'),
    (0x35, b'-', b'_'),
    (0x15, b'z', b'Z'),
    (0x2C, b'y', b'Y'),
];
static PC_FR: &PcChars = &[
    (0x02, b'&', b'1'),
    (0x03, 0, b'2'),
    (0x04, b'"', b'3'),
    (0x05, b'\'', b'4'),
    (0x06, b'(', b'5'),
    (0x07, b'-', b'6'),
    (0x08, 0, b'7'),
    (0x09, b'_', b'8'),
    (0x0A, 0, b'9'),
    (0x0B, 0, b'0'),
    (0x0C, b')', 0),
    (0x0D, b'=', b'+'),
    (0x1A, b'^', 0),
    (0x1B, b'$', 0),
    (0x27, b'm', b'M'),
    (0x28, 0, b'%'),
    (0x29, 0, 0),
    (0x2B, b'*', 0),
    (0x56, b'<', b'>'),
    (0x32, b',', b'?'),
    (0x33, b';', b'.'),
    (0x34, b':', b'/'),
    (0x35, b'!', 0),
    (0x10, b'a', b'A'),
    (0x1E, b'q', b'Q'),
    (0x11, b'z', b'Z'),
    (0x2C, b'w', b'W'),
];
static PC_DE_ALT: &PcChars = &[
    (0x08, b'{', 0),
    (0x09, b'[', 0),
    (0x0A, b']', 0),
    (0x0B, b'}', 0),
    (0x0C, b'\\', 0),
    (0x10, b'@', 0),
    (0x1B, b'~', 0),
    (0x56, b'|', 0),
];
static PC_FR_ALT: &PcChars = &[
    (0x03, b'~', 0),
    (0x04, b'#', 0),
    (0x05, b'{', 0),
    (0x06, b'[', 0),
    (0x07, b'|', 0),
    (0x08, b'`', 0),
    (0x09, b'\\', 0),
    (0x0A, b'^', 0),
    (0x0B, b'@', 0),
    (0x0C, b']', 0),
    (0x0D, b'}', 0),
];
static PC_PAD: &PcChars = &[
    (0x47, b'7', b'7'),
    (0x48, b'8', b'8'),
    (0x49, b'9', b'9'),
    (0x4B, b'4', b'4'),
    (0x4C, b'5', b'5'),
    (0x4D, b'6', b'6'),
    (0x4F, b'1', b'1'),
    (0x50, b'2', b'2'),
    (0x51, b'3', b'3'),
    (0x52, b'0', b'0'),
    (0x53, b'.', b'.'),
    (0x4A, b'-', b'-'),
    (0x4E, b'+', b'+'),
    (0x37, b'*', b'*'),
    (0xB5, b'/', b'/'),
];
/// a~z 의 PC 스캔 코드
static PC_LETTERS: [u8; 26] = [
    0x1E, 0x30, 0x2E, 0x20, 0x12, 0x21, 0x22, 0x23, 0x17, 0x24, 0x25, 0x26, 0x32, 0x31, 0x18, 0x19,
    0x10, 0x13, 0x1F, 0x14, 0x16, 0x2F, 0x11, 0x2D, 0x15, 0x2C,
];

/// 누른 키 상태 (9.0.23 `KeyState`)
#[derive(Clone)]
pub struct KeyState {
    pub held: [bool; 256],
    pub target: [MsxKey; 256],
    pub stamp: [u32; 256],
    pub clock: u32,
    pub shift_held: [bool; 2],
    pub altgr_held: bool,
}

/// 키 표 (9.0.23 의 전역 `table`·`alt_table`·`layout`·`mkbd`)
#[derive(Clone)]
pub struct Keymap {
    table: [[MsxKey; 2]; 256],
    alt: [MsxKey; 256],
    pub layout: u8,
    pub mkbd: u8,
    /// 사용자 키 배치 (9.0.23 `remap_to`, S2e-2): 0 = 기본, 0xFF = MSX 로 안 보냄, 그 밖 = 1 + 행 × 8 + 비트
    remap: [u8; 256],
    /// 바꾸기 전 기본 (Shift 없이 누른 MSX 키, 0 = 없음 — 9.0.23 `base_code`)
    base: [u8; 256],
}

impl Keymap {
    pub fn new(layout: u8, mkbd: u8) -> Self {
        Self {
            table: [[NONE; 2]; 256],
            alt: [NONE; 256],
            layout,
            mkbd,
            remap: [0; 256],
            base: [0; 256],
        }
    }

    /// 사용자 키 배치를 넣는다 (다음 [`Keymap::init`] 부터 — 9.0.23 `keymap_remap_set` + `input_init`). Shift 두 개는 바꿀 수 없다.
    pub fn set_remap(&mut self, r: &[u8; 256]) {
        self.remap = *r;
        self.remap[0x2A] = 0;
        self.remap[0x36] = 0;
    }

    /// 이 PC 키의 사용자 배치 (0 = 기본)
    pub fn remap(&self, key: usize) -> u8 {
        self.remap[key & 0xFF]
    }

    /// 이 PC 키의 기본 MSX 키 (1 + 행 × 8 + 비트, 0 = 없음 — 9.0.23 `keymap_default_get`)
    pub fn default_code(&self, key: usize) -> u8 {
        self.base[key & 0xFF]
    }

    /// 9.0.23 `apply_remap`: 기본을 적어 두고 사용자 배치를 표에 덮어씀(Shift 는 PC 그대로, AltGr 표도 지움)
    fn apply_remap(&mut self) {
        for k in 0..256 {
            let t = self.table[k][0];
            self.base[k] = if t.row >= 0 {
                (1 + t.row * 8 + t.bit) as u8
            } else {
                0
            };
        }
        for k in 0..256 {
            let r = self.remap[k];
            if r == 0 {
                continue;
            }
            let mut m = NONE;
            if r != 0xFF {
                m.row = ((r - 1) >> 3) as i8;
                m.bit = ((r - 1) & 7) as i8;
            }
            self.table[k] = [m, m];
            self.alt[k] = NONE;
        }
    }

    /// 독일·프랑스 배열은 오른쪽 Alt = AltGr
    pub fn altgr_layout(&self) -> bool {
        self.layout == KL_DE || self.layout == KL_FR
    }

    fn set(&mut self, key: usize, n: MsxKey, s: MsxKey) {
        self.table[key] = [n, s];
    }
    fn set1(&mut self, key: usize, m: MsxKey) {
        self.table[key] = [m, m];
    }

    fn char_key(&self, c: u8, letter: bool) -> MsxKey {
        if !(0x20..=0x7E).contains(&c) {
            return NONE;
        }
        let i = usize::from(c - 0x20);
        let mut e = if self.mkbd == KBD_JP {
            JP_MAP[i]
        } else {
            KBD_MAPS[kbd_index(self.mkbd)][i]
        };
        if e[0] == 0xFF {
            e = KBD_MAPS[0][i];
        }
        if e[0] == 0xFF {
            return NONE;
        }
        MsxKey {
            row: (e[0] >> 4) as i8,
            bit: (e[0] & 15) as i8,
            shift: if letter { -1 } else { (e[1] & 1) as i8 },
            mods: ((e[1] >> 1) & 3) as i8,
        }
    }

    fn char_layout(&mut self) {
        for (i, &sc) in PC_LETTERS.iter().enumerate() {
            let m = self.char_key(b'a' + i as u8, true);
            self.set1(usize::from(sc), m);
        }
        let (t, alt): (&PcChars, &PcChars) = match self.layout {
            KL_JP => (PC_JP, &[]),
            KL_UK => (PC_UK, &[]),
            KL_DE => (PC_DE, PC_DE_ALT),
            KL_FR => (PC_FR, PC_FR_ALT),
            _ => (PC_US, &[]),
        };
        for &(sc, lo, hi) in t {
            if lo.is_ascii_lowercase() {
                let m = self.char_key(lo, true);
                self.set1(usize::from(sc), m);
                continue;
            }
            let (n, s) = (self.char_key(lo, false), self.char_key(hi, false));
            self.set(usize::from(sc), n, s);
        }
        for &(sc, lo, _) in alt {
            self.alt[usize::from(sc)] = self.char_key(lo, false);
        }
        for &(sc, lo, hi) in PC_PAD {
            let (n, s) = (self.char_key(lo, false), self.char_key(hi, false));
            self.set(usize::from(sc), n, s);
        }
        if self.layout == KL_JP {
            self.set1(0x29, NONE);
            self.set1(0x70, k(6, 4));
        }
        if self.altgr_layout() {
            self.set1(0xDD, k(6, 4)); // 메뉴 키(E0 5D) = CODE
        }
    }

    /// 9.0.23 `keymap_init` (표 다시 만들기 + 상태 지우기 + 사용자 배치)
    pub fn init(&mut self, st: &mut KeyState) {
        self.init_base(st);
        self.apply_remap();
    }

    fn init_base(&mut self, st: &mut KeyState) {
        *st = KeyState::default();
        self.table = [[NONE; 2]; 256];
        self.alt = [NONE; 256];
        // 숫자 줄: 1~0 과 Shift 기호 (PC 미국식 → MSX 일본식)
        self.set(0x02, kn(0, 1), ks(0, 1));
        self.set(0x03, kn(0, 2), kn(1, 5));
        self.set(0x04, kn(0, 3), ks(0, 3));
        self.set(0x05, kn(0, 4), ks(0, 4));
        self.set(0x06, kn(0, 5), ks(0, 5));
        self.set(0x07, kn(0, 6), kn(1, 3));
        self.set(0x08, kn(0, 7), ks(0, 6));
        self.set(0x09, kn(1, 0), ks(2, 0));
        self.set(0x0A, kn(1, 1), ks(1, 0));
        self.set(0x0B, kn(0, 0), ks(1, 1));
        self.set(0x0C, kn(1, 2), ks(2, 5));
        self.set(0x0D, ks(1, 2), ks(1, 7));
        self.set(0x1A, kn(1, 6), ks(1, 6));
        self.set(0x1B, kn(2, 1), ks(2, 1));
        self.set(0x27, kn(1, 7), kn(2, 0));
        self.set(0x28, ks(0, 7), ks(0, 2));
        self.set(0x29, ks(1, 5), ks(1, 3));
        self.set(0x2B, kn(1, 4), ks(1, 4));
        self.set(0x33, kn(2, 2), ks(2, 2));
        self.set(0x34, kn(2, 3), ks(2, 3));
        self.set(0x35, kn(2, 4), ks(2, 4));
        // 글자 (Shift 는 PC 그대로)
        const LETTERS: [(u8, i8, i8); 26] = [
            (0x1E, 2, 6),
            (0x30, 2, 7),
            (0x2E, 3, 0),
            (0x20, 3, 1),
            (0x12, 3, 2),
            (0x21, 3, 3),
            (0x22, 3, 4),
            (0x23, 3, 5),
            (0x17, 3, 6),
            (0x24, 3, 7),
            (0x25, 4, 0),
            (0x26, 4, 1),
            (0x32, 4, 2),
            (0x31, 4, 3),
            (0x18, 4, 4),
            (0x19, 4, 5),
            (0x10, 4, 6),
            (0x13, 4, 7),
            (0x1F, 5, 0),
            (0x14, 5, 1),
            (0x16, 5, 2),
            (0x2F, 5, 3),
            (0x11, 5, 4),
            (0x2D, 5, 5),
            (0x15, 5, 6),
            (0x2C, 5, 7),
        ];
        for (sc, r, b) in LETTERS {
            self.set1(usize::from(sc), k(r, b));
        }
        // 특수키
        self.set1(0x39, k(8, 0)); // Space
        self.set1(0x1C, k(7, 7)); // Enter → RETURN
        self.set1(0x9C, k(7, 7)); // 키패드 Enter
        self.set1(0x0E, k(7, 5)); // BS
        self.set1(0x0F, k(7, 3)); // Tab
        self.set1(0x01, k(7, 2)); // Esc
        self.set1(0x1D, k(6, 1)); // 왼쪽 Ctrl → CTRL
        self.set1(0x38, k(6, 2)); // 왼쪽 Alt → GRAPH
        self.set1(0x3A, k(6, 3)); // Caps → CAPS
        self.set1(0xB8, k(6, 4)); // 한/영(E0 38) → CODE
        self.set1(0x9D, k(6, 1)); // 한자(E0 1D) → CTRL
        // F1~F5 만 MSX 로 (Shift+F1~F5 = F6~F10)
        self.set1(0x3B, k(6, 5));
        self.set1(0x3C, k(6, 6));
        self.set1(0x3D, k(6, 7));
        self.set1(0x3E, k(7, 0));
        self.set1(0x3F, k(7, 1));
        // 편집·방향
        self.set1(0xC7, k(8, 1)); // Home
        self.set1(0xD2, k(8, 2)); // Ins
        self.set1(0xD3, k(8, 3)); // Del
        self.set1(0xCB, k(8, 4)); // ←
        self.set1(0xC8, k(8, 5)); // ↑
        self.set1(0xD0, k(8, 6)); // ↓
        self.set1(0xCD, k(8, 7)); // →
        self.set1(0xCF, k(7, 4)); // End → STOP
        self.set1(0xC9, k(7, 6)); // PgUp → SELECT
        // 숫자 키패드 (Num Lock 과 무관하게 숫자)
        const PAD: [(u8, i8, i8); 10] = [
            (0x52, 0, 0),
            (0x4F, 0, 1),
            (0x50, 0, 2),
            (0x51, 0, 3),
            (0x4B, 0, 4),
            (0x4C, 0, 5),
            (0x4D, 0, 6),
            (0x47, 0, 7),
            (0x48, 1, 0),
            (0x49, 1, 1),
        ];
        for (sc, r, b) in PAD {
            self.set1(usize::from(sc), kn(r, b));
        }
        self.set1(0x4A, kn(1, 2)); // KP -
        self.set1(0x4E, ks(1, 7)); // KP +
        self.set1(0x37, ks(2, 0)); // KP *
        self.set1(0xB5, kn(2, 4)); // KP /
        self.set1(0x53, kn(2, 3)); // KP .

        if self.mkbd != KBD_JP || self.layout >= KL_DE {
            self.char_layout();
            return;
        }
        if self.layout == KL_JP {
            // 일본 106키: 기호 자리가 MSX 일본식 배열과 같음 → 자리 그대로, Shift 도 그대로
            const JP: [(u8, i8, i8); 22] = [
                (0x02, 0, 1),
                (0x03, 0, 2),
                (0x04, 0, 3),
                (0x05, 0, 4),
                (0x06, 0, 5),
                (0x07, 0, 6),
                (0x08, 0, 7),
                (0x09, 1, 0),
                (0x0A, 1, 1),
                (0x0B, 0, 0),
                (0x0C, 1, 2),
                (0x0D, 1, 3),
                (0x7D, 1, 4),
                (0x1A, 1, 5),
                (0x1B, 1, 6),
                (0x27, 1, 7),
                (0x28, 2, 0),
                (0x2B, 2, 1),
                (0x33, 2, 2),
                (0x34, 2, 3),
                (0x35, 2, 4),
                (0x73, 2, 5),
            ];
            for (sc, r, b) in JP {
                self.set1(usize::from(sc), k(r, b));
            }
            self.set1(0x29, NONE);
            self.set1(0x70, k(6, 4));
        }
    }

    /// 9.0.23 `keymap_event`
    pub fn event(&self, st: &mut KeyState, key: usize, pressed: bool) {
        let key = key & 0xFF;
        if key == 0xAA || key == 0xB6 {
            return; // 가짜 Shift
        }
        if key == 0x2A || key == 0x36 {
            st.shift_held[usize::from(key == 0x36)] = pressed;
            return;
        }
        if key == 0xB8 && self.altgr_layout() && self.remap[0xB8] == 0 {
            st.altgr_held = pressed;
            return;
        }
        if pressed {
            if st.held[key] {
                return; // 타이프매틱 반복 무시
            }
            let sh = st.shift_held[0] || st.shift_held[1];
            st.target[key] = if st.altgr_held && self.alt[key].row >= 0 {
                self.alt[key]
            } else {
                self.table[key][usize::from(sh)]
            };
            st.held[key] = true;
            st.clock = st.clock.wrapping_add(1);
            st.stamp[key] = st.clock;
        } else {
            st.held[key] = false;
        }
    }

    /// 이 키를 지금 누르면 들어갈 MSX 행 (−1 없음) — 9.0.23 `keymap_press_row`
    pub fn press_row(&self, st: &KeyState, key: usize) -> i8 {
        let key = key & 0xFF;
        if key == 0x2A || key == 0x36 || key == 0xAA || key == 0xB6 {
            return -1;
        }
        let sh = st.shift_held[0] || st.shift_held[1];
        let t = if st.altgr_held && self.alt[key].row >= 0 {
            self.alt[key]
        } else {
            self.table[key][usize::from(sh)]
        };
        t.row
    }

    /// 9.0.23 `keymap_matrix` (눌림 = 0)
    pub fn matrix(&self, st: &KeyState, m: &mut [u8; 16]) {
        *m = [0xFF; 16];
        let mut over: i8 = -1;
        let mut best = 0u32;
        for key in 0..256 {
            if !st.held[key] {
                continue;
            }
            let t = st.target[key];
            if t.row < 0 {
                continue;
            }
            m[t.row as usize] &= !(1u8 << t.bit);
            if t.shift >= 0 && st.stamp[key] >= best {
                best = st.stamp[key];
                over = t.shift;
            }
            if t.mods & 1 != 0 {
                m[6] &= !(1 << 2); // GRAPH
            }
            if t.mods & 2 != 0 {
                m[6] &= !(1 << 4); // CODE
            }
        }
        let shift = if over >= 0 {
            over != 0
        } else {
            st.shift_held[0] || st.shift_held[1]
        };
        if shift {
            m[6] &= !1;
        } else {
            m[6] |= 1;
        }
    }
}

impl Default for KeyState {
    fn default() -> Self {
        Self {
            held: [false; 256],
            target: [MsxKey {
                row: 0,
                bit: 0,
                shift: 0,
                mods: 0,
            }; 256],
            stamp: [0; 256],
            clock: 0,
            shift_held: [false; 2],
            altgr_held: false,
        }
    }
}

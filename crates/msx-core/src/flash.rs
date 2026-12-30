// made in Kim.T.W. 수정일 : 2026-12-30
//! AMD 형 플래시 칩 (D4). 정답지: 9.0.23 `src/flash.c`·`flash.h` (칩 표 — 크기·섹터·명령 주소·자동 선택 ID·CFI).
//!
//! 매퍼는 "칩 안 주소"로 [`FlashChip::write`] 를 부르고, 읽기 모드(자동 선택·CFI)면 [`id_page`] 를 창에 놓는다.
//! 칩 내용은 카트리지 롬 버퍼(기계 영역 메모리의 이어진 블록)를 그대로 쓴다.

/// 칩 종류 (9.0.23 `FlashType`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum FlashType {
    #[default]
    None = 0,
    /// 512 KiB, 섹터 64 KiB, 명령 555h/2AAh — Mega Flash ROM SCC·Matra INK
    Am29f040,
    /// 8 MiB, 처음 64 KiB 는 8 KiB 섹터, 명령 AAAh/555h(+워드), 자동 선택·CFI(N형) — Yamanooto
    S29gl064n,
    /// 같음 + CFI(S형), CFI 중 FFh 로도 되돌림 — ASCII16-X
    S29gl064s,
    /// 16 MiB, 섹터 128 KiB, 자동 선택 20/7E/19/21/01 — popolon Flash-ROM SCC
    M29w128,
    /// 1 MiB, 아래쪽 부트 블록 16K/8K/8K/32K + 64K, ID 20/5B, CPU A12 → 칩 A0 — Mega Flash ROM SCC+
    M29w800db,
}

struct Info {
    size: u32,
    boot_end: u32,
    boot_sector: u32,
    sector: u32,
    addr_mask: u32,
    a1: u32,
    a2: u32,
    word_ok: bool,
    gl: bool,
    cfi_ff_exit: bool,
    cfi_s: bool,
    id_mfr: u8,
    boot_kind: u8,
    a12_swap: bool,
    /// 8 KiB 조각마다 바뀜 표시를 남기는 칩 (9.0.23 `mark_map` — `.flash` 저장용)
    mark_map: bool,
}

const NONE: Info = Info {
    size: 0,
    boot_end: 0,
    boot_sector: 0,
    sector: 0,
    addr_mask: 0,
    a1: 0,
    a2: 0,
    word_ok: false,
    gl: false,
    cfi_ff_exit: false,
    cfi_s: false,
    id_mfr: 0,
    boot_kind: 0,
    a12_swap: false,
    mark_map: false,
};

fn info(t: FlashType) -> Info {
    match t {
        FlashType::None => NONE,
        FlashType::Am29f040 => Info { size: 512 << 10, sector: 0x10000, addr_mask: 0x7FF, a1: 0x555, a2: 0x2AA, ..NONE },
        FlashType::S29gl064n => Info {
            size: 8 << 20,
            boot_end: 0x10000,
            boot_sector: 0x2000,
            sector: 0x10000,
            addr_mask: 0xFFF,
            a1: 0xAAA,
            a2: 0x555,
            word_ok: true,
            gl: true,
            mark_map: true,
            ..NONE
        },
        FlashType::S29gl064s => Info { cfi_ff_exit: true, cfi_s: true, ..info(FlashType::S29gl064n) },
        FlashType::M29w128 => Info {
            size: 16 << 20,
            sector: 0x20000,
            addr_mask: 0xFFF,
            a1: 0xAAA,
            a2: 0x555,
            word_ok: true,
            gl: true,
            id_mfr: 0x20,
            mark_map: true,
            ..NONE
        },
        FlashType::M29w800db => Info {
            size: 1 << 20,
            boot_end: 0x10000,
            boot_sector: 0x2000,
            sector: 0x10000,
            addr_mask: 0xFFF,
            a1: 0xAAA,
            a2: 0x555,
            word_ok: true,
            id_mfr: 0x20,
            boot_kind: 1,
            a12_swap: true,
            ..NONE
        },
    }
}

/// 이 칩은 바뀐 8 KiB 조각 표시를 남기는가 (S29GL064N·S, M29W128 — 9.0.23 `mark_map`)
pub fn marks_fragments(t: FlashType) -> bool {
    info(t).mark_map
}

/// 칩 크기 (바이트) — 롬 버퍼를 이만큼 FFh 로 채워 잡는다 (9.0.23 `msx_cart_alloc_size`)
pub fn chip_size(t: FlashType) -> u32 {
    info(t).size
}

/// 자동 선택·CFI 중 창에 보일 8 KiB 의 종류 (0 = 읽기 모드)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdPage {
    /// 29F040: 01/A4
    Am,
    /// M29W800DB: 20/5B
    St,
    /// M29W128 자동 선택
    M128,
    /// S29GL064 자동 선택
    Gl,
    /// CFI N형
    CfiN,
    /// CFI S형
    CfiS,
}

/// S29GL064 CFI 표 (9.0.23 `gl_cfi16`)
fn gl_cfi16(n: u32, sm: bool) -> u16 {
    const TN: [u8; 8] = [7, 7, 10, 0, 3, 5, 4, 0];
    const TS: [u8; 8] = [8, 8, 9, 16, 3, 3, 1, 0];
    let t = if sm { &TS } else { &TN };
    let n = n & 0x7F;
    if n < 0x10 {
        if !sm {
            return 0xFFFF;
        }
        return match n {
            0 => 0x0001,
            1 => 0x227E,
            3 => 0xFF0A,
            0xE => 0x2210,
            0xF => 0x2200,
            _ => 0xFFFF,
        };
    }
    match n {
        0x10 => u16::from(b'Q'),
        0x11 => u16::from(b'R'),
        0x12 => u16::from(b'Y'),
        0x13 => 0x02,
        0x14 => 0x00,
        0x15 => 0x40,
        0x16..=0x1A => 0x00,
        0x1B => 0x27,
        0x1C => 0x36,
        0x1D | 0x1E => 0x00,
        0x1F..=0x26 => u16::from(t[(n - 0x1F) as usize]),
        0x27 => 0x17,
        0x28 => 0x02,
        0x29 => 0x00,
        0x2A => {
            if sm {
                8
            } else {
                5
            }
        }
        0x2B => 0x00,
        0x2C => 2,
        0x2D => 7,
        0x2E => 0,
        0x2F => 0x20,
        0x30 => 0,
        0x31 => 0x7E,
        0x32 | 0x33 => 0,
        0x34 => 1,
        0x35..=0x3C => 0,
        0x40 => u16::from(b'P'),
        0x41 => u16::from(b'R'),
        0x42 => u16::from(b'I'),
        0x43 => u16::from(b'1'),
        0x44 => u16::from(b'3'),
        0x45 => 0x20,
        0x46 => 2,
        0x47 => 1,
        0x48 => 0,
        0x49 => 8,
        0x4A | 0x4B => 0,
        0x4C => 2,
        0x4D => 0xB5,
        0x4E => 0xC5,
        0x4F => 0x02,
        0x50 => 1,
        _ => 0xFFFF,
    }
}

/// ID·CFI 창 8 KiB 를 `out` 에 채움 (9.0.23 `id_init` 의 표)
pub fn fill_id_page(p: IdPage, out: &mut [u8]) {
    for (i, o) in out.iter_mut().enumerate().take(8192) {
        *o = match p {
            IdPage::Am => [0x01, 0xA4, 0x00, 0x00][i & 3],
            IdPage::St => [0x20, 0x5B, 0x00, 0x00][i & 3],
            IdPage::M128 => match (i >> 1) & 0x0F {
                0 => 0x20,
                1 => 0x7E,
                3 => 0x19,
                0xE => 0x21,
                0xF => 0x01,
                _ => 0x00,
            },
            IdPage::Gl => match (i >> 1) & 0x0F {
                0 => 0x01,
                1 => 0x7E,
                2 => 0x00,
                3 => 0x0A,
                0xE => 0x10,
                0xF => 0x00,
                _ => 0xFF,
            },
            IdPage::CfiN | IdPage::CfiS => {
                let r = gl_cfi16((i as u32 >> 1) & 0x7F, p == IdPage::CfiS);
                if i & 1 != 0 { (r >> 8) as u8 } else { r as u8 }
            }
        };
    }
}

/// 칩 종류에서 쓰는 ID 창 (자동 선택, CFI) — 9.0.23 `flash_id_page` 가 고르는 것
pub fn id_pages(t: FlashType) -> (IdPage, Option<IdPage>) {
    let f = info(t);
    if !f.gl {
        return (if f.id_mfr != 0 { IdPage::St } else { IdPage::Am }, None);
    }
    let cfi = if f.cfi_s { IdPage::CfiS } else { IdPage::CfiN };
    (if f.id_mfr != 0 { IdPage::M128 } else { IdPage::Gl }, Some(cfi))
}

/// 플래시 칩 상태 (9.0.23 `FlashChip`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FlashChip {
    pub kind: FlashType,
    pub step: u8,
    /// 0 = 읽기, 1 = 자동 선택(ID), 2 = CFI
    pub mode: u8,
    /// 마지막 [`FlashChip::write`] 가 내용을 바꾼 범위 (칩 버퍼 안 바이트 위치·길이, 길이 0 = 안 바꿈). 부르는 쪽이 읽고 [`FlashChip::take_touch`] 로 지움.
    /// 9.0.23 `mark()` 자리 — 상태 파일에는 안 적음
    pub touch_off: u32,
    pub touch_len: u32,
}

impl FlashChip {
    /// 9.0.23 `flash_reset`: 읽기 모드로
    pub fn reset(&mut self) {
        self.step = 0;
        self.mode = 0;
    }

    /// 지금 창에 놓을 ID 창 (읽기 모드면 `None`) — 9.0.23 `flash_id_page`
    pub fn id_page(&self) -> Option<IdPage> {
        if self.mode == 0 {
            return None;
        }
        let (id, cfi) = id_pages(self.kind);
        Some(if self.mode == 2 { cfi.unwrap_or(id) } else { id })
    }

    /// 마지막 쓰기가 바꾼 범위를 꺼내고 지움 (`None` = 안 바꿈)
    pub fn take_touch(&mut self) -> Option<(u32, u32)> {
        let r = (self.touch_len != 0).then_some((self.touch_off, self.touch_len));
        self.touch_len = 0;
        r
    }

    /// 9.0.23 `flash_write`: `data` = 칩 내용(롬 버퍼), `fa` = 칩 안 주소. 읽기 모드가 바뀌면 true (창을 다시 맞출 것).
    pub fn write(&mut self, data: &mut [u8], fa: u32, v: u8) -> bool {
        self.touch_len = 0;
        let t = info(self.kind);
        let size = data.len() as u32;
        if t.size == 0 || size == 0 {
            return false;
        }
        let mut fa = fa;
        let mut lo = fa & t.addr_mask;
        if t.a12_swap {
            lo = (((fa & 0xFFF) << 1) | ((fa >> 12) & 1)) & t.addr_mask; // CPU A12 → 칩 A0
        }
        let at = |want: u32| if t.word_ok { (lo | 1) == (want | 1) } else { lo == want };
        let was = self.mode;
        let mut st = self.step;
        if t.gl {
            fa %= size;
            if self.mode != 0 {
                // 자동 선택·CFI 중: 되돌리기 / CFI 질의만
                let cfi_cmd = v == 0x98 && ((fa >> 1) & 0xFF) == 0x55;
                if v == 0xF0 || (self.mode == 2 && v == 0xFF && t.cfi_ff_exit) {
                    self.mode = 0;
                } else if cfi_cmd {
                    self.mode = 2;
                }
                self.step = 0;
                return was != self.mode;
            }
        } else if v == 0xF0 && self.step != 3 {
            // (쓰기 명령 바로 뒤의 F0h 는 "되돌리기"가 아니라 쓸 값이다)
            self.step = 0;
            self.mode = 0;
            return was != self.mode;
        }
        if st == 3 {
            data[(fa % size) as usize] &= v; // 바이트 쓰기 (1 → 0 만)
            self.touch_off = fa % size;
            self.touch_len = 1;
            st = 0;
        } else if v == 0xF0 {
            st = 0;
        } else if st == 0 && at(t.a1) && v == 0xAA {
            st = 1;
        } else if st == 0 && t.gl && v == 0x98 && ((fa >> 1) & 0xFF) == 0x55 {
            self.mode = 2;
            st = 0;
        } else if st == 1 && at(t.a2) && v == 0x55 {
            st = 2;
        } else if st == 2 && at(t.a1) && v == 0x90 {
            self.mode = 1;
            st = 0;
        } else if st == 2 && at(t.a1) && v == 0xA0 {
            st = 3;
        } else if st == 2 && at(t.a1) && v == 0x80 {
            st = 4;
        } else if st == 4 && at(t.a1) && v == 0xAA {
            st = 5;
        } else if st == 5 && at(t.a2) && v == 0x55 {
            st = 6;
        } else if st == 6 && v == 0x30 {
            // 섹터 지우기
            let (mut base, mut len) = if t.boot_kind == 1 && fa < 0x10000 {
                if fa < 0x4000 {
                    (0, 0x4000)
                } else if fa < 0x8000 {
                    (fa & !0x1FFF, 0x2000)
                } else {
                    (0x8000, 0x8000)
                }
            } else if t.boot_end != 0 && fa < t.boot_end {
                (fa & !(t.boot_sector - 1), t.boot_sector)
            } else {
                (fa & !(t.sector - 1), t.sector)
            };
            if !t.gl {
                base %= size;
            }
            if base >= size {
                base %= size;
            }
            if base + len > size {
                len = size - base;
            }
            data[base as usize..(base + len) as usize].fill(0xFF);
            self.touch_off = base;
            self.touch_len = len;
            st = 0;
        } else if st == 6 && at(t.a1) && v == 0x10 {
            data.fill(0xFF); // 칩 전체 지우기
            self.touch_off = 0;
            self.touch_len = size;
            st = 0;
        } else {
            st = 0;
        }
        self.step = st;
        was != self.mode
    }
}

impl FlashType {
    /// 저장 파일의 번호 → 종류
    fn from_u8(k: u8) -> Option<Self> {
        [Self::None, Self::Am29f040, Self::S29gl064n, Self::S29gl064s, Self::M29w128, Self::M29w800db].into_iter().find(|t| *t as u8 == k)
    }
}

impl crate::state::Field for FlashChip {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::state::en(v, "kind", &mut self.kind, |t| t as u8, FlashType::from_u8);
        crate::st_fields!(v, self; step, mode);
        v.leave();
    }
}


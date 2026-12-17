// made in Kim.T.W. 수정일 : 2026-12-13
//! T6963C — MV-30 의 240 × 64 점 LCD 제어기. gearmulator `framework/hardwareLib/t6963c.cpp` 이식 (GPL-3.0).
//!
//! 글자 화면(CG 롬 또는 CG 램 글꼴)과 그림 화면을 겹쳐(OR·XOR·AND) 한 장의 흑백 그림으로 만든다. 글꼴 폭은 6 점(40 칸).
//! CG 롬(모듈의 1 KiB 글꼴, `mv30_lcd_font.bin`)은 들고 있지 않고 그릴 때 빌린다. 없으면 롬 글자 자리는 빈칸으로 그린다.
//! 그림은 [`Lcd::render`] 로 한 점 한 비트(줄당 30 바이트, 왼쪽 점 = 높은 비트)로 뽑는다 — 화면이 바뀌었는지는 [`Lcd::generation`].

/// 화면 폭 (점)
pub const WIDTH: usize = 240;
/// 화면 높이 (점)
pub const HEIGHT: usize = 64;
/// 그림 한 줄 바이트 수
pub const STRIDE: usize = WIDTH / 8;
/// 그림 전체 바이트 수
pub const BYTES: usize = STRIDE * HEIGHT;
/// CG 롬 크기
pub const CG_ROM_SIZE: usize = 0x400;

const FONT: usize = 6;
const MEM: usize = 0x8000;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Auto {
    Read,
    Write,
    None,
}

/// T6963C 한 개 (화면 메모리 32 KiB)
#[derive(Clone)]
pub struct Lcd {
    memory: [u8; MEM],
    data: u16,
    address: u16,
    graphic_home: u16,
    text_home: u16,
    graphic_area: u16,
    text_area: u16,
    cg_ram_offset: u16,
    mode: u8,
    display_mode: u8,
    read_data: u8,
    auto: Auto,
    generation: u32,
}

impl Default for Lcd {
    fn default() -> Self {
        Self::new()
    }
}

impl Lcd {
    pub const fn new() -> Self {
        Self {
            memory: [0; MEM],
            data: 0,
            address: 0,
            graphic_home: 0,
            text_home: 0,
            graphic_area: 0,
            text_area: 0,
            cg_ram_offset: 0,
            mode: 0,
            display_mode: 0,
            read_data: 0,
            auto: Auto::None,
            generation: 0,
        }
    }

    pub fn reset(&mut self) {
        let g = self.generation.wrapping_add(1);
        *self = Self::new();
        self.generation = g;
    }

    /// 화면이 바뀔 때마다 1 씩 는다 (그리는 쪽이 바뀐 때만 다시 그리게)
    pub fn generation(&self) -> u32 {
        self.generation
    }

    /// 화면 표시 방식 (0x9x 명령의 아래 4 비트: 4 = 글자, 8 = 그림)
    pub fn display_mode(&self) -> u8 {
        self.display_mode
    }

    #[inline]
    fn changed(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }

    /// 읽기: `offset` 1 = 상태, 0 = 데이터
    pub fn read(&mut self, offset: u16) -> u8 {
        if offset & 1 != 0 {
            return 0x2f; // STA0-3 (명령·데이터·자동 읽기·자동 쓰기 준비) · STA5
        }
        if self.auto == Auto::Read {
            let v = self.memory[usize::from(self.address) & (MEM - 1)];
            self.address = self.address.wrapping_add(1);
            return v;
        }
        self.read_data
    }

    /// 쓰기: `offset` 1 = 명령, 0 = 데이터
    pub fn write(&mut self, offset: u16, v: u8) {
        if offset & 1 != 0 {
            self.command(v);
            return;
        }
        if self.auto == Auto::Write {
            self.memory[usize::from(self.address) & (MEM - 1)] = v;
            self.address = self.address.wrapping_add(1);
            self.changed();
            return;
        }
        self.data = (u16::from(v) << 8) | (self.data >> 8);
    }

    fn command(&mut self, c: u8) {
        if c & 0xf0 == 0x20 {
            if c & 0x0f == 0x02 {
                self.cg_ram_offset = (self.data & 0x1f) << 11;
            } else if c & 0x0f == 0x04 {
                self.address = self.data;
            }
        } else if c & 0xfd == 0x40 {
            if c & 2 != 0 {
                self.graphic_home = self.data;
            } else {
                self.text_home = self.data;
            }
        } else if c & 0xfd == 0x41 {
            if c & 2 != 0 {
                self.graphic_area = self.data;
            } else {
                self.text_area = self.data;
            }
        } else if c & 0xf0 == 0x80 {
            self.mode = c & 0x0f;
            self.changed();
        } else if c & 0xf0 == 0x90 {
            self.display_mode = c & 0x0f;
            self.changed();
        } else if c & 0xfe == 0xb0 {
            self.auto = if c & 1 != 0 { Auto::Read } else { Auto::Write };
        } else if c & 0xfe == 0xb2 {
            self.auto = Auto::None;
        } else if c & 0xf0 == 0xc0 {
            let a = usize::from(self.address) & (MEM - 1);
            if c & 1 != 0 {
                self.read_data = self.memory[a];
            } else {
                self.memory[a] = (self.data >> 8) as u8;
                self.changed();
            }
            match c & 0x0e {
                0 => self.address = self.address.wrapping_add(1),
                2 => self.address = self.address.wrapping_sub(1),
                _ => {}
            }
        } else if c & 0xf0 == 0xf0 {
            let a = usize::from(self.address) & (MEM - 1);
            if c & 8 != 0 {
                self.memory[a] |= 1 << (c & 7);
            } else {
                self.memory[a] &= !(1 << (c & 7));
            }
            self.changed();
        }
    }

    /// 화면 그림을 한 점 한 비트로 (`cg_rom` = 1 KiB 글꼴, 비면 롬 글자는 빈칸). 왼쪽 점이 높은 비트
    pub fn render(&self, cg_rom: &[u8], out: &mut [u8; BYTES]) {
        out.fill(0);
        let set = |out: &mut [u8; BYTES], x: usize, y: usize, op: u8, pixel: u8| {
            let i = y * STRIDE + x / 8;
            let bit = 0x80u8 >> (x % 8);
            let cur = u8::from(out[i] & bit != 0);
            let v = match op {
                0 => cur | pixel,
                1 => cur ^ pixel,
                3 => cur & pixel,
                _ => cur,
            };
            if v != 0 {
                out[i] |= bit;
            } else {
                out[i] &= !bit;
            }
        };
        let lines = HEIGHT / 8;
        if self.display_mode & 4 != 0 && self.text_area != 0 {
            let mut address = self.text_home;
            for y in 0..lines {
                for x in 0..usize::from(self.text_area) {
                    let ch = self.memory[usize::from(address) & (MEM - 1)];
                    address = address.wrapping_add(1);
                    for cy in 0..8 {
                        let bits = if self.mode & 8 == 0 && ch < 0x80 {
                            if cg_rom.len() >= CG_ROM_SIZE { cg_rom[usize::from(ch) * 8 + cy] } else { 0 }
                        } else {
                            let glyph = if self.mode & 8 != 0 { u16::from(ch) } else { u16::from(ch & 0x7f) };
                            self.memory[usize::from(self.cg_ram_offset.wrapping_add(glyph * 8).wrapping_add(cy as u16)) & (MEM - 1)]
                        };
                        for cx in 0..FONT {
                            let px = x * FONT + cx;
                            let py = y * 8 + cy;
                            if px < WIDTH && py < HEIGHT {
                                set(out, px, py, 0, (bits >> (FONT - 1 - cx)) & 1);
                            }
                        }
                    }
                }
            }
        }
        if self.display_mode & 8 != 0 && self.graphic_area != 0 {
            let mut address = self.graphic_home;
            for y in 0..HEIGHT {
                for x in 0..usize::from(self.graphic_area) {
                    let bits = self.memory[usize::from(address) & (MEM - 1)];
                    address = address.wrapping_add(1);
                    for bit in 0..FONT {
                        let px = x * FONT + bit;
                        if px >= WIDTH {
                            continue;
                        }
                        set(out, px, y, self.mode & 7, (bits >> (FONT - 1 - bit)) & 1);
                    }
                }
            }
        }
    }
}


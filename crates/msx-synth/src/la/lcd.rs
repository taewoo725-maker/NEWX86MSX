// made in Kim.T.W. 수정일 : 2026-12-16
//! LA 보드의 글자 화면 (SED1200, 20 글자). gearmulator `hardwareLib/sed1200` 이식.
//!
//! 원저작자 고지: BSD-3-Clause, Olivier Galibert · Gearmulator contributors (MAME 의 SED1200 구현 바탕).

/// 글자 칸 수
pub const COLUMNS: usize = 20;

/// SED1200 화면 컨트롤러
pub struct Lcd {
    text: [u8; COLUMNS],
    cg: [u8; 64],
    cursor: u8,
    cg_address: u8,
    decrement: bool,
    blinking: bool,
    cursor_on: bool,
    display_on: bool,
    two_lines: bool,
}

impl Default for Lcd {
    fn default() -> Self {
        Self::new()
    }
}

impl Lcd {
    /// 새 화면
    pub const fn new() -> Self {
        Self {
            text: [b' '; COLUMNS],
            cg: [0; 64],
            cursor: 0,
            cg_address: 0,
            decrement: false,
            blinking: false,
            cursor_on: false,
            display_on: false,
            two_lines: false,
        }
    }

    /// 리셋
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 화면의 20 글자 (0~7 은 사용자 글자)
    pub fn text(&self) -> &[u8; COLUMNS] {
        &self.text
    }

    /// 사용자 글자 `index`(0~7) 의 8 줄
    pub fn cg_char(&self, index: usize) -> [u8; 8] {
        let mut out = [0; 8];
        out.copy_from_slice(&self.cg[(index & 7) * 8..][..8]);
        out
    }

    /// 화면이 켜져 있나
    pub fn is_on(&self) -> bool {
        self.display_on
    }

    /// 커서 (칸, 보이는가, 깜박이는가)
    pub fn cursor(&self) -> (u8, bool, bool) {
        (self.cursor, self.cursor_on, self.blinking)
    }

    fn step_cursor(&mut self) {
        if self.decrement {
            if self.cursor != 0 && (!self.two_lines || self.cursor != 10) {
                self.cursor -= 1;
            }
        } else if (!self.two_lines || self.cursor != 9) && self.cursor != 19 {
            self.cursor += 1;
        }
    }

    /// 글자 하나
    pub fn write_data(&mut self, data: u8) {
        if let Some(c) = self.text.get_mut(usize::from(self.cursor)) {
            *c = data;
        }
        self.step_cursor();
    }

    /// 명령 하나
    pub fn write_control(&mut self, data: u8) {
        match data {
            0x04 | 0x05 => self.decrement = data & 1 != 0,
            0x06 | 0x07 => self.step_cursor(),
            0x0a | 0x0b => self.blinking = data & 1 != 0,
            0x0c | 0x0d => self.display_on = data & 1 != 0,
            0x0e | 0x0f => self.cursor_on = data & 1 != 0,
            0x10 => self.reset(),
            0x12 | 0x13 => self.two_lines = data & 1 != 0,
            _ => {
                if data & 0xf0 == 0x20 {
                    self.cg_address = (data & 3) * 8;
                } else if data & 0xe0 == 0x40 {
                    self.cg[usize::from(self.cg_address)] = data & 0x1f;
                    self.cg_address = (self.cg_address + 1) & 31;
                } else if data & 0x80 != 0 {
                    self.cursor = if self.two_lines {
                        (if data & 0x40 != 0 { 10 } else { 0 }) + (data & 0x3f).min(9)
                    } else {
                        (data & 0x3f).min(19)
                    };
                }
            }
        }
    }
}

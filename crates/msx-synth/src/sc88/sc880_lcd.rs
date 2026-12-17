// made in Kim.T.W. 수정일 : 2026-12-11
//! SC-880 의 점 화면 — 게이트 어레이의 LCD 길(SC-88Pro 에서는 글자 모듈이 달리는 그 길)로 펌웨어가 쓴다.
//! gearmulator `88emu` 의 `boards/sc880Lcd.cpp` 이식 (GPL-3.0). 컨트롤러 칩 이름은 모른다. 펌웨어가 쓰는 것만 흉내 낸다.
//!
//! 명령 (펌웨어 화면 갱신 루틴과 초기화 순서에서 읽은 것):
//! - 0x20~0x3F : 바이트 칸(가로) 고르기. 한 바이트 = 점 여덟 개, 맨 위 비트가 왼쪽
//! - 0x80~0xBF : 줄(세로) 고르기. 데이터 한 바이트를 쓸 때마다 한 줄 아래로 간다
//! - 0xE0~0xFF : 밝기. 시스템 설정 값을 0xE0 에 합쳐 보낸다
//!
//! 화면은 바이트 17칸 x 34줄 (136 x 34 점) 이고, 그림으로는 위에서 두 줄을 건너뛴 32 줄을 보인다.
//! 그 밖의 초기화 명령(0x03, 0xF0 …)은 받기만 하고 풀이하지 않는다. 첫 명령을 받으면 화면이 켜진 것으로 본다.
//! 글자판 가운데 줄에 있는 일곱 칸 숫자(25 칸)는 화면 메모리 비트에서 뽑는다.

/// 점 그림 가로
pub const LCD_WIDTH: usize = 136;
/// 점 그림 세로
pub const LCD_HEIGHT: usize = 32;
/// 일곱 칸 숫자 개수
pub const STRIP_DIGITS: usize = 25;

/// 화면 메모리가 한 줄에 가진 바이트 수 (5비트 칸 주소가 닿는 곳)
const COLUMNS: usize = 32;
/// 화면 메모리 줄 수 (6비트 줄 주소가 닿는 곳)
const LINES: usize = 64;

/// 숫자 한 칸의 선분(a b c d e f g 점)이 바이트 안에서 앉는 자리 {줄, 비트} (위쪽 반바이트 기준, 아래쪽 반바이트는 4 낮다).
/// 펌웨어의 숫자표(11:0EBC, 11:0EE4)에서 읽은 것. 여덟째(소수점)는 숫자를 쓸 때마다 지워지는 비트다.
const SEGMENT_BITS: [(u8, u8); 8] = [(0, 7), (0, 4), (0, 5), (1, 5), (1, 6), (1, 7), (0, 6), (1, 4)];

/// 스물다섯 숫자 칸(왼쪽부터)을 모는 {바이트 칸, 반바이트 밀림 (0 = 위쪽, 4 = 아래쪽, 0xff = 안 씀)}
const DIGITS: [(u8, u8); STRIP_DIGITS] = [
    (1, 0),
    (1, 4),
    (2, 0),
    (2, 4),
    (3, 0), // 파트: 묶음 글자, 십, 일
    (4, 4),
    (5, 0),
    (5, 4), // PERF
    (6, 0),
    (6, 4),
    (7, 0), // PATCH
    (8, 4),
    (9, 0),
    (8, 0), // TONE
    (10, 0),
    (10, 4),
    (11, 0), // RHY
    (12, 4),
    (13, 0),
    (13, 4), // M-FX
    (14, 0),
    (14, 4),
    (15, 0), // SYS
    (15, 4),
    (16, 0), // UTIL
];

/// SC-880 점 화면
pub struct Sc880Lcd {
    ram: [u8; COLUMNS * LINES],
    column: u8,
    line: u8,
    contrast: u8,
    initialised: bool,
}

impl Default for Sc880Lcd {
    fn default() -> Self {
        Self::new()
    }
}

impl Sc880Lcd {
    /// 꺼진 빈 화면
    pub const fn new() -> Self {
        Self { ram: [0; COLUMNS * LINES], column: 0, line: 0, contrast: 0, initialised: false }
    }

    /// 전원을 다시 넣은 상태로
    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.column = 0;
        self.line = 0;
        self.contrast = 0;
        self.initialised = false;
    }

    /// 명령 한 바이트
    pub fn write_instruction(&mut self, instr: u8) {
        self.initialised = true;
        if instr >= 0xe0 {
            self.contrast = instr & 0x1f;
        } else if instr >= 0x80 {
            self.line = instr & 0x3f;
        } else if (0x20..0x40).contains(&instr) {
            self.column = instr & 0x1f;
        }
    }

    /// 데이터 한 바이트 (쓰고 나면 한 줄 아래로)
    pub fn write_data(&mut self, data: u8) {
        self.ram[usize::from(self.line) * COLUMNS + usize::from(self.column)] = data;
        self.line = (self.line + 1) & (LINES as u8 - 1);
    }

    /// 컨트롤러가 첫 명령을 받아 화면이 켜졌나
    pub fn is_display_on(&self) -> bool {
        self.initialised
    }

    /// 밝기 (0~31)
    pub fn contrast(&self) -> u8 {
        self.contrast
    }

    /// 점 그림: 한 점에 한 바이트 (1 = 켜짐), 가로 줄 순서, `LCD_WIDTH * LCD_HEIGHT` 바이트 이상이어야 한다
    pub fn render_mono(&self, out: &mut [u8]) {
        for y in 0..LCD_HEIGHT {
            for x in 0..LCD_WIDTH {
                if let Some(p) = out.get_mut(y * LCD_WIDTH + x) {
                    *p = (self.ram[(y + 2) * COLUMNS + x / 8] >> (7 - x % 8)) & 1;
                }
            }
        }
    }

    /// 일곱 칸 숫자 스물다섯 개의 선분 비트 (비트 0~6 = a b c d e f g, 비트 7 = 점)
    pub fn digit_segments(&self) -> [u8; STRIP_DIGITS] {
        let mut out = [0u8; STRIP_DIGITS];
        for (seg_out, &(column, shift)) in out.iter_mut().zip(DIGITS.iter()) {
            if shift == 0xff {
                continue;
            }
            let mut segments = 0u8;
            for (s, &(line, bit)) in SEGMENT_BITS.iter().enumerate() {
                let byte = self.ram[usize::from(line) * COLUMNS + usize::from(column)];
                if (byte >> (bit - shift)) & 1 != 0 {
                    segments |= 1 << s;
                }
            }
            *seg_out = segments;
        }
        out
    }
}

impl core::fmt::Debug for Sc880Lcd {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Sc880Lcd").field("on", &self.initialised).field("contrast", &self.contrast).finish_non_exhaustive()
    }
}

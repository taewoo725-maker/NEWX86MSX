// made in Kim.T.W. 수정일 : 2026-12-13
//! JV-1080 앞면 글자 LCD (2 줄 × 40 글자, HD44780 꼴 명령). 원본 gearmulator 는 화면을 만들지 않았다:
//! 펌웨어는 DMA 0 번으로 게이트 어레이의 두 화면 레지스터(0x38 = 명령, 0x39 = 자료)에 한 바이트씩 쓴다.
//! 우리는 그 바이트를 받아 글자 메모리(DDRAM)와 사용자 글꼴(CGRAM 8 글자 × 8 줄)만 따라간다 — 소리에는 아무 영향이 없다.
//! (2026-12-13 PC 시험: 부팅 뒤 "GM MODE … Piano 1   part= 1" / "PLAY" 가 그대로 읽힘)

/// 한 줄 글자 수
pub const COLS: usize = 40;
/// 줄 수
pub const ROWS: usize = 2;
/// 사용자 글꼴 바이트 (8 글자 × 8 줄, 줄마다 아래 5 비트)
pub const CGRAM: usize = 64;
/// 게이트 어레이의 명령 레지스터
pub const REG_CMD: u8 = 0x38;
/// 게이트 어레이의 자료 레지스터
pub const REG_DATA: u8 = 0x39;

/// HD44780 꼴 글자 LCD 의 필요한 부분
#[derive(Clone, Copy)]
pub struct Lcd {
    /// DDRAM 128 바이트 (윗줄 0x00~0x27, 아랫줄 0x40~0x67)
    dd: [u8; 128],
    cg: [u8; CGRAM],
    addr: u8,
    /// 자료가 CGRAM 으로 가나 (아니면 DDRAM)
    to_cg: bool,
    /// 주소가 늘어나나 (아니면 줄어듦)
    inc: bool,
    on: bool,
    /// 바뀔 때마다 하나씩 (읽는 쪽이 바뀐 것만 다시 그리게)
    seq: u32,
}

impl Default for Lcd {
    fn default() -> Self {
        Self::new()
    }
}

impl Lcd {
    pub const fn new() -> Self {
        Self { dd: [b' '; 128], cg: [0; CGRAM], addr: 0, to_cg: false, inc: true, on: false, seq: 0 }
    }

    /// DDRAM 주소 한 칸 옮기기 (두 줄 모드: 0x27 다음은 0x40, 0x67 다음은 0x00)
    fn step_dd(a: u8, inc: bool) -> u8 {
        match (a, inc) {
            (0x27, true) => 0x40,
            (0x67, true) => 0x00,
            (0x40, false) => 0x27,
            (0x00, false) => 0x67,
            (a, true) => a.wrapping_add(1) & 0x7f,
            (a, false) => a.wrapping_sub(1) & 0x7f,
        }
    }

    /// 명령 바이트
    pub fn command(&mut self, v: u8) {
        if v & 0x80 != 0 {
            self.addr = v & 0x7f;
            self.to_cg = false;
        } else if v & 0x40 != 0 {
            self.addr = v & 0x3f;
            self.to_cg = true;
        } else if v & 0x20 != 0 {
            // 기능 설정 (8비트·2 줄) — 따라갈 것 없음
        } else if v & 0x10 != 0 {
            // 커서 옮기기 (화면 밀기는 이 펌웨어가 쓰지 않음)
            if v & 0x08 == 0 && !self.to_cg {
                self.addr = Self::step_dd(self.addr, v & 0x04 != 0);
            }
        } else if v & 0x08 != 0 {
            let on = v & 0x04 != 0;
            if on != self.on {
                self.on = on;
                self.seq = self.seq.wrapping_add(1);
            }
        } else if v & 0x04 != 0 {
            self.inc = v & 0x02 != 0;
        } else if v & 0x02 != 0 {
            self.addr = 0;
            self.to_cg = false;
        } else if v & 0x01 != 0 {
            self.dd = [b' '; 128];
            self.addr = 0;
            self.to_cg = false;
            self.inc = true;
            self.seq = self.seq.wrapping_add(1);
        }
    }

    /// 자료 바이트
    pub fn data(&mut self, v: u8) {
        if self.to_cg {
            let a = usize::from(self.addr & 0x3f);
            if self.cg[a] != v & 0x1f {
                self.cg[a] = v & 0x1f;
                self.seq = self.seq.wrapping_add(1);
            }
            self.addr = if self.inc { self.addr.wrapping_add(1) } else { self.addr.wrapping_sub(1) } & 0x3f;
        } else {
            let a = usize::from(self.addr & 0x7f);
            if self.dd[a] != v {
                self.dd[a] = v;
                self.seq = self.seq.wrapping_add(1);
            }
            self.addr = Self::step_dd(self.addr, self.inc);
        }
    }

    /// 화면이 켜져 있나
    pub fn on(&self) -> bool {
        self.on
    }

    /// 줄 `row`(0·1)의 40 글자 (0~7 = 사용자 글꼴)
    pub fn line(&self, row: usize) -> [u8; COLS] {
        let base = if row == 0 { 0 } else { 0x40 };
        let mut out = [b' '; COLS];
        out.copy_from_slice(&self.dd[base..base + COLS]);
        out
    }

    /// 두 줄을 이어 80 글자로
    pub fn text(&self) -> [u8; COLS * ROWS] {
        let mut out = [b' '; COLS * ROWS];
        out[..COLS].copy_from_slice(&self.line(0));
        out[COLS..].copy_from_slice(&self.line(1));
        out
    }

    /// 사용자 글꼴 8 글자 × 8 줄 (줄마다 아래 5 비트, 높은 비트가 왼쪽)
    pub fn cgram(&self) -> &[u8; CGRAM] {
        &self.cg
    }

    /// 바뀐 횟수 (같으면 그대로)
    pub fn seq(&self) -> u32 {
        self.seq
    }
}


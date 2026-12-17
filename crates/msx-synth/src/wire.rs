// made in Kim.T.W. 수정일 : 2026-12-13
//! MIDI IN 선 흉내: 한꺼번에 몰려 온 바이트를 받아 두었다가 실기처럼 선 속도로 하나씩 보드에 넣는다.
//!
//! SC-88 계열 보드의 서브 MCU 대기줄(기록 64 개)·직렬 줄(255 바이트)은 선 속도로 들어오는 것을 전제로 한 크기라, 곡 첫머리의 16 채널 설정이나
//! 롬을 다 읽은 뒤 한꺼번에 다시 보내는 설정이 그대로 들어가면 뒤쪽이 버려졌다 (2026-12-13 점검 5·6번: 음색·음량이 틀린 채 시작, 남는 음).

/// 줄 크기 (16 KiB — 선 속도로 5 초 어치)
pub const WIRE_CAP: usize = 16 * 1024;
/// 새 메시지를 받기 시작할 때 남아 있어야 하는 자리
const HEADROOM: usize = 4;

/// 선 흉내 줄. 32 kHz 표본마다 [`WireQueue::tick`] 을 한 번 부른다.
pub struct WireQueue {
    buf: [u8; WIRE_CAP],
    head: usize,
    len: usize,
    /// 다음 바이트를 보낼 때까지 남은 표본 수 (1/256 표본)
    wait: u32,
    /// 자리가 없어 지금 메시지를 버리는 중 (다음 상태 바이트까지)
    skip: bool,
    dropped: u32,
}

impl Default for WireQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl WireQueue {
    pub const fn new() -> Self {
        Self { buf: [0; WIRE_CAP], head: 0, len: 0, wait: 0, skip: false, dropped: 0 }
    }

    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.wait = 0;
        self.skip = false;
    }

    /// 바이트 하나 넣기. 자리가 없으면 메시지째로 버리고 센다
    pub fn push(&mut self, b: u8) {
        let realtime = b >= 0xF8;
        if !realtime {
            if b & 0x80 != 0 && b != 0xF7 {
                self.skip = WIRE_CAP - self.len < HEADROOM;
                if self.skip {
                    self.dropped = self.dropped.saturating_add(1);
                }
            }
            if self.skip {
                return;
            }
        }
        if self.len >= WIRE_CAP {
            if !realtime {
                self.skip = true;
                self.dropped = self.dropped.saturating_add(1);
            }
            return;
        }
        self.buf[(self.head + self.len) % WIRE_CAP] = b;
        self.len += 1;
    }

    /// 표본 하나가 지남: 보낼 때가 된 바이트가 있으면 돌려준다. `gap` = 바이트 사이 (1/256 표본)
    #[inline]
    pub fn tick(&mut self, gap: u32) -> Option<u8> {
        if self.wait > 256 {
            self.wait -= 256;
            return None;
        }
        if self.len == 0 {
            self.wait = 0;
            return None;
        }
        // 남은 소수 몫을 다음 간격에 넘겨 평균 속도를 맞춘다
        self.wait = (self.wait + gap).saturating_sub(256);
        let b = self.buf[self.head];
        self.head = (self.head + 1) % WIRE_CAP;
        self.len -= 1;
        Some(b)
    }

    /// 버린 메시지 수 (켠 뒤 모두)
    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    /// 줄에 남은 바이트
    pub fn backlog(&self) -> u32 {
        self.len as u32
    }
}

/// 31.25 kbaud(3125 바이트/초)를 32 kHz 표본으로 잰 바이트 사이 (1/256 표본)
pub const GAP_MIDI: u32 = 32_000 * 256 / 3125;
/// XPGS 직렬 입력이 받아 가는 속도(11 표본에 1 바이트)
pub const GAP_XPGS: u32 = 11 * 256;


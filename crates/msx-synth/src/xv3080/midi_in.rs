// made in Kim.T.W. 수정일 : 2026-12-13
//! XV-3080 MIDI 입력 늦춤 — gearmulator `synthLib/midiRateLimiter.cpp` 를 이 보드(`miig5.cpp`)가 쓰는 설정대로 옮긴 것:
//! 3125 바이트/초, 사건 순서 지킴, GM·GS 리셋이 다 나간 뒤 0.05 초 쉼.
//!
//! 원본은 MIDI 를 "사건"(완성된 메시지) 단위 줄로 받는다. 우리는 GS 음원 자리에서 바이트를 하나씩 받으므로 들어오는 쪽에서 메시지를 맞춘다:
//! - 줄에는 **완성된 메시지만** 올라간다 (짓는 중인 메시지는 줄 끝 뒤에 붙여 두었다가 다 오면 한꺼번에 올린다).
//!   그래서 보내는 쪽은 메시지 도중의 빈 줄을 만나지 않고, SysEx 는 F7 까지 다 온 뒤에야 나가기 시작한다 (원본 `currentSysexReady`).
//! - 러닝 스테이터스로 온 메시지는 상태 바이트를 채워 넣어 올리고, 선에 내보낼 때 원본처럼 같은 상태 바이트를 다시 줄인다 (`beginEvent`).
//! - 줄이 가득 차면 **메시지 통째로** 버린다 (반쪽 메시지는 절대 펌웨어에 가지 않는다 — JV-1080 의 바이트 링처럼 중간이 빠지지 않음).
//!   버린 수는 [`MidiIn::dropped`]. 줄은 64 KiB 라 선 빠르기로 20 초어치다.
//! - 실시간 바이트(F8~FF)는 짓는 중인 메시지 앞에 끼워 바로 올린다 (원본 파서도 실시간 사건을 먼저 낸다).
//!
//! 원본에서 뺀 것: 재생 위치 끊김(`transportDiscontinuity`)과 그때 보내는 All Sound Off, SysEx 거르개·쉼(이 보드는 안 씀).

/// 줄 크기 (선 빠르기로 약 21 초)
pub const CAP: usize = 0x1_0000;
/// 3125 / 32000 = 25 / 256: 1/256 바이트 단위로 센다
const CREDIT_PER_SAMPLE: u32 = 25;
const CREDIT_ONE: u32 = 256;
/// GM·GS 리셋 뒤 쉬는 표본 수 (원본 `setResetPause(0.05f)`, 32 kHz)
pub const RESET_PAUSE: u32 = 32_000 / 20;

/// 상태 바이트 뒤 자료 바이트 수 (채널 메시지·시스템 공통)
const fn data_len(status: u8) -> u8 {
    match status & 0xf0 {
        0xc0 | 0xd0 => 1,
        0x80..=0xe0 => 2,
        _ => match status {
            0xf1 | 0xf3 => 1,
            0xf2 => 2,
            _ => 0,
        },
    }
}

/// MIDI IN 줄과 선 빠르기 흉내
pub struct MidiIn {
    buf: [u8; CAP],
    head: usize,
    /// 올린(완성된) 바이트 수
    len: usize,
    /// 줄 끝 뒤에 짓는 중인 바이트 수
    pend: usize,
    /// 짓는 중인 메시지가 넘쳐 버려지는 중 (끝날 때 센다)
    skip: bool,
    // ---- 들어오는 쪽 파서
    /// 러닝 스테이터스 (채널 메시지만, 0 = 없음)
    in_status: u8,
    /// 짓는 중인 메시지에 남은 자료 바이트 수
    need: u8,
    in_sysex: bool,
    // ---- 내보내는 쪽
    credit: u32,
    pause: u32,
    /// 선에 마지막으로 나간 채널 상태 바이트 (원본 `m_runningStatus`)
    wire_status: u8,
    sysex: [u8; 11],
    sysex_len: usize,
    out_sysex: bool,
    dropped: u32,
}

impl Default for MidiIn {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiIn {
    pub const fn new() -> Self {
        Self {
            buf: [0; CAP],
            head: 0,
            len: 0,
            pend: 0,
            skip: false,
            in_status: 0,
            need: 0,
            in_sysex: false,
            credit: 0,
            pause: 0,
            wire_status: 0,
            sysex: [0; 11],
            sysex_len: 0,
            out_sysex: false,
            dropped: 0,
        }
    }

    /// 다 비운다 (전원 리셋)
    pub fn clear(&mut self) {
        let dropped = self.dropped;
        self.head = 0;
        self.len = 0;
        self.pend = 0;
        self.skip = false;
        self.in_status = 0;
        self.need = 0;
        self.in_sysex = false;
        self.credit = 0;
        self.pause = 0;
        self.wire_status = 0;
        self.sysex_len = 0;
        self.out_sysex = false;
        self.dropped = dropped;
    }

    /// 아직 선에 안 나간 완성 메시지 바이트 수 (원본 `midiInBacklog`)
    pub fn backlog(&self) -> usize {
        self.len
    }

    /// 줄이 가득 차 통째로 버린 메시지 수 (켠 뒤 모두)
    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    fn pend_push(&mut self, b: u8) {
        if self.skip {
            return;
        }
        if self.len + self.pend >= CAP {
            self.pend = 0;
            self.skip = true;
            return;
        }
        self.buf[(self.head + self.len + self.pend) % CAP] = b;
        self.pend += 1;
    }

    /// 짓던 메시지를 줄에 올린다 (넘쳤던 것이면 버린 수만 센다)
    fn commit(&mut self) {
        if self.skip {
            self.dropped = self.dropped.wrapping_add(1);
        } else {
            self.len += self.pend;
        }
        self.pend = 0;
        self.skip = false;
    }

    /// 짓던 메시지를 버린다 (끝나지 않은 채 다른 상태 바이트가 왔다 — 잘못된 입력)
    fn abort(&mut self) {
        if self.pend > 0 || self.skip {
            self.dropped = self.dropped.wrapping_add(1);
        }
        self.pend = 0;
        self.skip = false;
        self.need = 0;
        self.in_sysex = false;
    }

    /// 실시간 바이트: 짓는 중인 바이트를 한 칸 밀고 그 앞에 올린다
    fn push_realtime(&mut self, b: u8) {
        if self.len + self.pend >= CAP {
            self.dropped = self.dropped.wrapping_add(1);
            return;
        }
        let base = self.head + self.len;
        let mut i = self.pend;
        while i > 0 {
            self.buf[(base + i) % CAP] = self.buf[(base + i - 1) % CAP];
            i -= 1;
        }
        self.buf[base % CAP] = b;
        self.len += 1;
    }

    /// MIDI IN 바이트 하나 (어떤 끊김이 와도 반쪽 메시지는 올리지 않는다)
    pub fn push(&mut self, b: u8) {
        if b >= 0xf8 {
            self.push_realtime(b);
            return;
        }
        if b == 0xf7 {
            if self.in_sysex {
                self.pend_push(b);
                self.commit();
                self.in_sysex = false;
            }
            return;
        }
        if b >= 0x80 {
            self.abort();
            if b == 0xf0 {
                self.in_status = 0;
                self.in_sysex = true;
                self.pend_push(b);
                return;
            }
            if b >= 0xf0 {
                // 시스템 공통: 러닝 스테이터스를 지운다. F4·F5 는 정의 안 된 바이트라 버린다
                self.in_status = 0;
                if b == 0xf4 || b == 0xf5 {
                    return;
                }
            } else {
                self.in_status = b;
            }
            self.pend_push(b);
            self.need = data_len(b);
            if self.need == 0 {
                self.commit();
            }
            return;
        }
        // 자료 바이트
        if self.in_sysex {
            self.pend_push(b);
        } else if self.need > 0 {
            self.pend_push(b);
            self.need -= 1;
            if self.need == 0 {
                self.commit();
            }
        } else if self.in_status != 0 {
            // 러닝 스테이터스: 상태 바이트를 채워 넣는다
            self.pend_push(self.in_status);
            self.pend_push(b);
            self.need = data_len(self.in_status) - 1;
            if self.need == 0 {
                self.commit();
            }
        }
        // 상태 없는 자료 바이트는 버린다
    }

    fn peek(&self) -> Option<u8> {
        (self.len > 0).then(|| self.buf[self.head])
    }

    fn pop(&mut self) -> Option<u8> {
        let b = self.peek()?;
        self.head = (self.head + 1) % CAP;
        self.len -= 1;
        Some(b)
    }

    /// 표본 하나만큼 선에 내보낸다. 보낸 바이트마다 `send`.
    pub fn process_sample(&mut self, send: &mut dyn FnMut(u8)) {
        if self.pause > 0 {
            self.pause -= 1;
            return;
        }
        // 같은 채널 상태가 이어지면 상태 바이트는 선에 안 나간다 (원본 `beginEvent` 의 러닝 스테이터스)
        while let Some(b) = self.peek() {
            if (0x80..0xf0).contains(&b) && b == self.wire_status {
                self.pop();
            } else {
                break;
            }
        }
        if self.len == 0 {
            return;
        }
        self.credit += CREDIT_PER_SAMPLE;
        while self.credit >= CREDIT_ONE {
            let Some(b) = self.pop() else { break };
            self.credit -= CREDIT_ONE;
            self.note_sent(b);
            send(b);
        }
    }

    /// 나간 바이트로 러닝 스테이터스와 SysEx 를 따라가다 GM 리셋(F0 7E xx 09 xx F7)·GS 리셋(F0 41 xx 42 12 40 00 7F 00 xx F7)이 끝나면 쉼을 건다
    fn note_sent(&mut self, b: u8) {
        if (0x80..0xf0).contains(&b) {
            self.wire_status = b;
        } else if (0xf0..0xf8).contains(&b) {
            self.wire_status = 0;
        }
        if b == 0xf0 {
            self.out_sysex = true;
            self.sysex_len = 0;
        }
        if !self.out_sysex {
            return;
        }
        if self.sysex_len < self.sysex.len() {
            self.sysex[self.sysex_len] = b;
        }
        self.sysex_len += 1;
        if b == 0xf7 {
            self.out_sysex = false;
            let s = &self.sysex;
            let gm = self.sysex_len == 6 && s[1] == 0x7e && s[3] == 0x09;
            let gs = self.sysex_len == 11
                && s[1] == 0x41
                && s[3] == 0x42
                && s[4] == 0x12
                && s[5] == 0x40
                && s[6] == 0
                && s[7] == 0x7f
                && s[8] == 0;
            if gm || gs {
                self.pause = RESET_PAUSE;
            }
        }
    }
}


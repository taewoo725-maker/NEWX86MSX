// made in Kim.T.W. 수정일 : 2026-11-24
//! USB MIDI 1.0 (오디오 클래스 MIDIStreaming): 4바이트 사건 꾸러미 ↔ MIDI 바이트 흐름. 계산만 한다.
//!
//! 꾸러미: `[케이블 번호(상위 4비트) | 코드 인덱스 CIN(하위 4비트), MIDI 바이트 1~3]`.
//! CIN 이 그 꾸러미에 든 유효 바이트 수를 정한다.

/// CIN → 유효 MIDI 바이트 수. 쓰지 않는 코드(0, 1)는 `None`.
pub fn cin_len(cin: u8) -> Option<usize> {
    match cin & 0x0F {
        0x2 | 0x6 | 0xC | 0xD => Some(2),
        0x3 | 0x4 | 0x7 | 0x8 | 0x9 | 0xA | 0xB | 0xE => Some(3),
        0x5 | 0xF => Some(1),
        _ => None,
    }
}

/// 장치가 보낸 버퍼(4바이트 꾸러미들)를 풀어 `f(케이블, 바이트들)`을 꾸러미마다 부른다. 쓰지 않는 코드·0 꾸러미는 건너뛴다.
pub fn parse_events(buf: &[u8], f: &mut dyn FnMut(u8, &[u8])) -> usize {
    let mut n = 0;
    for p in buf.as_chunks::<4>().0 {
        if let Some(len) = cin_len(p[0]) {
            f(p[0] >> 4, &p[1..1 + len]);
            n += 1;
        }
    }
    n
}

/// MIDI 바이트 흐름을 USB 꾸러미로 만드는 상태 기계(러닝 스테이터스·시스템 익스클루시브 처리).
#[derive(Debug, Clone, Copy, Default)]
pub struct Encoder {
    cable: u8,
    status: u8,
    buf: [u8; 3],
    have: usize,
    need: usize,
    in_sysex: bool,
}

fn data_len(status: u8) -> usize {
    match status & 0xF0 {
        0xC0 | 0xD0 => 1,
        0x80 | 0x90 | 0xA0 | 0xB0 | 0xE0 => 2,
        _ => 0,
    }
}

impl Encoder {
    pub const fn new(cable: u8) -> Self {
        Self { cable: cable & 0x0F, status: 0, buf: [0; 3], have: 0, need: 0, in_sysex: false }
    }

    fn packet(&self, cin: u8, a: u8, b: u8, c: u8) -> [u8; 4] {
        [(self.cable << 4) | cin, a, b, c]
    }

    /// MIDI 바이트 하나를 넣는다. 꾸러미가 완성되면 돌려준다(실시간 메시지 0xF8..=0xFF 는 즉시 1바이트 꾸러미).
    pub fn push(&mut self, b: u8) -> Option<[u8; 4]> {
        if b >= 0xF8 {
            return Some(self.packet(0xF, b, 0, 0));
        }
        if b & 0x80 != 0 {
            // 상태 바이트
            match b {
                0xF0 => {
                    self.in_sysex = true;
                    self.buf = [0xF0, 0, 0];
                    self.have = 1;
                    self.need = 0;
                    return None;
                }
                0xF7 => {
                    // 시스템 익스클루시브 끝: 모인 바이트 수에 따라 CIN 5/6/7
                    let r = if self.in_sysex {
                        Some(match self.have {
                            0 => self.packet(0x5, 0xF7, 0, 0),
                            1 => self.packet(0x6, self.buf[0], 0xF7, 0),
                            _ => self.packet(0x7, self.buf[0], self.buf[1], 0xF7),
                        })
                    } else {
                        None
                    };
                    self.in_sysex = false;
                    self.have = 0;
                    self.status = 0;
                    return r;
                }
                0xF1 | 0xF3 => {
                    self.in_sysex = false;
                    self.status = 0;
                    self.buf[0] = b;
                    self.have = 1;
                    self.need = 2;
                    return None;
                }
                0xF2 => {
                    self.in_sysex = false;
                    self.status = 0;
                    self.buf[0] = b;
                    self.have = 1;
                    self.need = 3;
                    return None;
                }
                0xF4..=0xF6 => {
                    self.in_sysex = false;
                    self.status = 0;
                    return if b == 0xF6 { Some(self.packet(0x5, b, 0, 0)) } else { None };
                }
                _ => {
                    self.in_sysex = false;
                    self.status = b;
                    self.buf[0] = b;
                    self.have = 1;
                    self.need = 1 + data_len(b);
                    return None;
                }
            }
        }
        // 데이터 바이트
        if self.in_sysex {
            self.buf[self.have] = b;
            self.have += 1;
            if self.have == 3 {
                self.have = 0;
                return Some(self.packet(0x4, self.buf[0], self.buf[1], self.buf[2]));
            }
            // sysex 시작 후 첫 3바이트는 [F0, d1, d2]: have 로 위치 추적
            return None;
        }
        if self.have == 0 && self.status != 0 {
            // 러닝 스테이터스: 상태 바이트를 다시 채운다
            self.buf[0] = self.status;
            self.have = 1;
            self.need = 1 + data_len(self.status);
        }
        if self.need == 0 {
            return None; // 상태 없이 온 데이터 바이트: 버림
        }
        self.buf[self.have] = b;
        self.have += 1;
        if self.have == self.need {
            let s = self.buf[0];
            let p = match self.need {
                2 => {
                    let cin = if s & 0xF0 == 0xF0 { 0x2 } else { s >> 4 };
                    self.packet(cin, s, self.buf[1], 0)
                }
                _ => {
                    let cin = if s == 0xF2 { 0x3 } else { s >> 4 };
                    self.packet(cin, s, self.buf[1], self.buf[2])
                }
            };
            self.have = 0;
            if s & 0xF0 == 0xF0 {
                self.need = 0;
            }
            return Some(p);
        }
        None
    }
}


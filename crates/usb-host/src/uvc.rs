// made in Kim.T.W. 수정일 : 2026-12-08
//! USB 카메라(UVC) — 하드웨어를 만지지 않는 부분: 설정 서술자에서 압축 없는(YUY2) 영상 찾기, 시작 협상(probe/commit) 값,
//! 패킷을 모아 한 장 만들기, YUY2 → RGB. 시험판 조사용 [`survey`] 도 여기 있다.

use crate::desc::Setup;
use core::fmt::Arguments;

/// 받을 영상 크기
pub const WIDTH: usize = 320;
pub const HEIGHT: usize = 240;
/// 한 장의 바이트 (YUY2 = 점마다 2 바이트)
pub const FRAME_BYTES: usize = WIDTH * HEIGHT * 2;
/// 대체 설정 표 칸 수
pub const MAX_ALTS: usize = 12;

/// 영상 보내기의 대체 설정 하나(등시성 IN 끝점)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Alt {
    pub alt: u8,
    pub ep: u8,
    /// 패킷 하나의 바이트와 한 µ프레임에 보내는 패킷 수(1~3)
    pub packet: u16,
    pub per: u8,
    pub interval: u8,
}

impl Alt {
    /// 한 번(ESIT)에 올 수 있는 바이트
    pub fn payload(&self) -> u32 {
        u32::from(self.packet) * u32::from(self.per)
    }
}

/// 설정 서술자에서 찾은 카메라
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Camera {
    pub config_value: u8,
    /// 영상 보내기 인터페이스 번호
    pub iface: u8,
    /// UVC 판(BCD) — 협상 자료 길이가 다르다
    pub version: u16,
    pub format: u8,
    pub frame: u8,
    /// 장 간격(100 ns)
    pub interval: u32,
    pub alts: [Alt; MAX_ALTS],
    pub n_alts: usize,
}

impl Camera {
    /// 한 번에 `need` 바이트를 받을 수 있는 가장 작은 대체 설정 (없으면 가장 큰 것)
    pub fn alt_for(&self, need: u32) -> Option<Alt> {
        let all = &self.alts[..self.n_alts];
        all.iter().filter(|a| a.payload() >= need).min_by_key(|a| a.payload()).or_else(|| all.iter().max_by_key(|a| a.payload())).copied()
    }

    /// 협상 자료 길이
    pub fn probe_len(&self) -> usize {
        if self.version >= 0x0150 {
            48
        } else if self.version >= 0x0110 {
            34
        } else {
            26
        }
    }

    /// 처음 보내는 협상 값: 형식·크기·간격만 정하고 나머지는 장치에 맡긴다
    pub fn probe_data(&self) -> [u8; 48] {
        let mut d = [0u8; 48];
        d[0] = 1; // bmHint: 장 간격을 지켜 달라
        d[2] = self.format;
        d[3] = self.frame;
        d[4..8].copy_from_slice(&self.interval.to_le_bytes());
        d
    }
}

/// 장치가 돌려준 협상 값의 "한 번에 보낼 최대 바이트"(dwMaxPayloadTransferSize)
pub fn max_payload(probe: &[u8]) -> u32 {
    le32(probe, 22)
}

const PROBE: u16 = 0x0100;
const COMMIT: u16 = 0x0200;

fn request(dir_in: bool, req: u8, selector: u16, iface: u8, len: usize) -> Setup {
    let mut s = [0u8; 8];
    s[0] = if dir_in { 0xA1 } else { 0x21 };
    s[1] = req;
    s[2..4].copy_from_slice(&selector.to_le_bytes());
    s[4] = iface;
    s[6..8].copy_from_slice(&(len as u16).to_le_bytes());
    s
}

/// SET_CUR(PROBE)
pub fn set_probe(c: &Camera) -> Setup {
    request(false, 0x01, PROBE, c.iface, c.probe_len())
}

/// GET_CUR(PROBE)
pub fn get_probe(c: &Camera) -> Setup {
    request(true, 0x81, PROBE, c.iface, c.probe_len())
}

/// SET_CUR(COMMIT)
pub fn set_commit(c: &Camera) -> Setup {
    request(false, 0x01, COMMIT, c.iface, c.probe_len())
}

/// 설정 서술자(앞부분이면 된다)에 영상 인터페이스가 있는가
pub fn is_video(cfg: &[u8]) -> bool {
    let mut at = 0;
    while at + 9 <= cfg.len() {
        let len = usize::from(cfg[at]);
        if len < 2 {
            break;
        }
        if cfg[at + 1] == 4 && cfg[at + 5] == 0x0E {
            return true;
        }
        at += len;
    }
    false
}

/// 설정 서술자 전체에서 [`WIDTH`]x[`HEIGHT`] 압축 없는 YUY2 와 등시성 대체 설정을 찾는다.
pub fn find(cfg: &[u8]) -> Option<Camera> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let mut c = Camera { config_value: cfg[5], ..Camera::default() };
    let mut at = 0;
    // 지금 인터페이스: (하위 분류, 번호, 대체 설정) — 영상이 아니면 0
    let (mut sub, mut num, mut alt) = (0u8, 0u8, 0u8);
    let mut yuy2 = false;
    let mut found = false;
    while at + 2 <= cfg.len() {
        let len = usize::from(cfg[at]);
        if len < 2 || at + len > cfg.len() {
            break;
        }
        let d = &cfg[at..at + len];
        at += len;
        match d[1] {
            4 if len >= 9 => {
                sub = if d[5] == 0x0E { d[6] } else { 0 };
                (num, alt) = (d[2], d[3]);
            }
            // 영상 조절 머리: UVC 판
            0x24 if sub == 1 && len >= 5 && d[2] == 1 => c.version = le16(d, 3),
            0x24 if sub == 2 && len >= 5 && (!found || num == c.iface) => match d[2] {
                0x04 if len >= 21 => {
                    yuy2 = &d[5..9] == b"YUY2";
                    if yuy2 && !found {
                        c.format = d[3];
                    }
                }
                0x06 | 0x10 => yuy2 = false,
                0x05 if len >= 25 && yuy2 && !found && usize::from(le16(d, 5)) == WIDTH && usize::from(le16(d, 7)) == HEIGHT => {
                    (c.iface, c.frame, c.interval) = (num, d[3], le32(d, 21));
                    found = true;
                }
                _ => {}
            },
            5 if sub == 2 && len >= 7 && found && num == c.iface && alt != 0 => {
                let size = le16(d, 4);
                if d[3] & 3 == 1 && d[2] & 0x80 != 0 && c.n_alts < MAX_ALTS {
                    c.alts[c.n_alts] = Alt { alt, ep: d[2], packet: size & 0x7FF, per: ((size >> 11) & 3) as u8 + 1, interval: d[6] };
                    c.n_alts += 1;
                }
            }
            _ => {}
        }
    }
    (found && c.n_alts > 0).then_some(c)
}

/// 패킷을 모아 한 장을 만든다. 크기가 정해진 영상이라 [`FRAME_BYTES`] 가 다 차면 한 장이다.
#[derive(Debug, Clone, Copy, Default)]
pub struct Assembler {
    pos: usize,
    /// 지금 모으는 장의 표시(FID)
    fid: Option<u8>,
    /// 이 장은 버린다(오류 패킷·넘침)
    bad: bool,
    done: bool,
    /// 다 못 모으고 버린 장 수
    pub dropped: u32,
}

impl Assembler {
    /// 패킷 하나(머리 포함). 이번 패킷으로 `frame` 에 한 장이 다 모였으면 `true`.
    pub fn push(&mut self, pkt: &[u8], frame: &mut [u8]) -> bool {
        if pkt.len() < 2 {
            return false;
        }
        let head = usize::from(pkt[0]);
        if head < 2 || head > pkt.len() {
            return false;
        }
        let flags = pkt[1];
        if self.fid != Some(flags & 1) {
            if self.fid.is_some() && !self.done && self.pos > 0 {
                self.dropped = self.dropped.wrapping_add(1);
            }
            (self.fid, self.pos, self.bad, self.done) = (Some(flags & 1), 0, false, false);
        }
        self.bad |= flags & 0x40 != 0;
        let data = &pkt[head..];
        if self.done || self.bad || data.is_empty() {
            return false;
        }
        let end = self.pos + data.len();
        if end > FRAME_BYTES || end > frame.len() {
            self.bad = true;
            self.dropped = self.dropped.wrapping_add(1);
            return false;
        }
        frame[self.pos..end].copy_from_slice(data);
        self.pos = end;
        self.done = end == FRAME_BYTES;
        self.done
    }

    /// 패킷 하나를 잃었다: 이 장은 맞지 않으므로 버린다
    pub fn lost(&mut self) {
        if !self.done && !self.bad {
            self.bad = true;
            self.dropped = self.dropped.wrapping_add(1);
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

/// 보는 쪽 조절: 좌우 뒤집기, 밝기·대비(-5..=5)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub mirror: bool,
    pub bright: i8,
    pub contrast: i8,
}

/// YUY2 한 장 → `0x00RRGGBB` ([`WIDTH`] x [`HEIGHT`] 점). BT.601 정수 계산.
pub fn to_rgb(yuy2: &[u8], look: Look, put: &mut dyn FnMut(usize, u32)) {
    // 밝기 한 칸 = 12, 대비 한 칸 = 10 % (256 = 그대로)
    let add = i32::from(look.bright) * 12;
    let gain = 256 + i32::from(look.contrast) * 26;
    let level = |y: u8| (((i32::from(y) - 128) * gain) >> 8) + 128 + add;
    let clip = |v: i32| v.clamp(0, 255) as u32;
    for (row, line) in yuy2.as_chunks::<{ WIDTH * 2 }>().0.iter().take(HEIGHT).enumerate() {
        for (pair, q) in line.as_chunks::<4>().0.iter().enumerate() {
            let (u, v) = (i32::from(q[1]) - 128, i32::from(q[3]) - 128);
            let (r, g, b) = ((359 * v) >> 8, (88 * u + 183 * v) >> 8, (454 * u) >> 8);
            for k in 0..2 {
                let y = level(q[k * 2]);
                let x = pair * 2 + k;
                let x = if look.mirror { WIDTH - 1 - x } else { x };
                put(row * WIDTH + x, (clip(y + r) << 16) | (clip(y - g) << 8) | clip(y + b));
            }
        }
    }
}

fn le16(d: &[u8], at: usize) -> u16 {
    d.get(at..at + 2).map_or(0, |b| u16::from_le_bytes([b[0], b[1]]))
}

fn le32(d: &[u8], at: usize) -> u32 {
    d.get(at..at + 4).map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// 설정 서술자 전체(`cfg`)에서 영상 보내기(VideoStreaming) 쪽을 훑어 한 줄씩 `line` 에 넘긴다.
pub fn survey(cfg: &[u8], line: &mut dyn FnMut(Arguments<'_>)) {
    let mut at = 0;
    // (영상 보내기 인터페이스 안인가, 인터페이스 번호, 대체 설정)
    let (mut vs, mut num, mut alt) = (false, 0u8, 0u8);
    while at + 2 <= cfg.len() {
        let len = usize::from(cfg[at]);
        if len < 2 || at + len > cfg.len() {
            break;
        }
        let d = &cfg[at..at + len];
        at += len;
        match d[1] {
            // 인터페이스: 분류 0x0E 영상, 하위 2 = 영상 보내기
            4 if len >= 9 => {
                vs = d[5] == 0x0E && d[6] == 2;
                (num, alt) = (d[2], d[3]);
            }
            0x24 if vs && len >= 5 => match d[2] {
                0x04 | 0x10 if len >= 21 => {
                    let name = core::str::from_utf8(&d[5..9]).unwrap_or("?");
                    let kind = if d[2] == 0x04 { "uncompressed" } else { "frame based" };
                    line(format_args!("if {num} format {}: {name} ({kind})", d[3]));
                }
                0x06 => line(format_args!("if {num} format {}: MJPEG (compressed)", d[3])),
                0x05 | 0x07 | 0x11 if len >= 25 => {
                    // 기본 간격(100 ns): 압축 없음·MJPEG 은 21, frame based 는 17
                    let step = le32(d, if d[2] == 0x11 { 17 } else { 21 });
                    let fps = 10_000_000u32.checked_div(step).unwrap_or(0);
                    line(format_args!("  {}x{} {fps}fps", le16(d, 5), le16(d, 7)));
                }
                _ => {}
            },
            // 끝점: 속성 1 = 등시성, 2 = 대량
            5 if vs && len >= 7 => {
                let how = match d[3] & 3 {
                    1 => "isoch",
                    2 => "bulk",
                    _ => "other",
                };
                let size = le16(d, 4);
                line(format_args!("if {num} alt {alt}: {how} {}x{} bytes", ((size >> 11) & 3) + 1, size & 0x7FF));
            }
            _ => {}
        }
    }
}


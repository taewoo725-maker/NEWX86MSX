// made in Kim.T.W. 수정일 : 2026-12-13
//! 표준 MIDI 파일(.mid, SMF 0·1·2) 재생기 — MIDI 기기 전면창의 파일 단추가 고른 곡을 그 기기로 보낸다 (마스터님 2026-12-12).
//! MSX 를 모르는 부품: 곡 바이트를 받아 표본 시계로 박자를 세고, 때가 된 MIDI 메시지를 "이 창 안 몇 번째 표본" 과 함께 내준다.
//!
//! - 여러 트랙(형식 1·2)은 틱 차례로 합쳐 한 줄로 연주한다 (템포 바뀜은 어느 트랙에 있어도 그 틱부터).
//! - 메타 이벤트는 템포(FF 51)·트랙 끝(FF 2F)만 쓰고 나머지는 건너뛴다. 시스템 익스클루시브(F0)는 F0 을 붙여, F7 탈출은 그대로 보낸다.
//! - 메모리를 따로 잡지 않는다 (트랙 [`MAX_TRACKS`] 개까지, 넘는 트랙은 버림).

/// 한 곡에서 연주하는 트랙 수 최대
pub const MAX_TRACKS: usize = 64;

/// 파일을 못 푸는 까닭
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SmfError {
    /// `MThd` 머리가 없거나 잘림
    NotSmf,
    /// 트랙이 하나도 없음
    NoTracks,
}

#[derive(Clone, Copy, Debug, Default)]
struct Track {
    /// 다음에 읽을 자리와 트랙 끝 (파일 안 위치)
    pos: usize,
    end: usize,
    /// 다음 이벤트의 절대 틱 (`None` = 끝난 트랙)
    next: Option<u64>,
    /// 달리는 상태 바이트 (running status)
    run: u8,
}

/// 곡 하나를 연주하는 상태. 곡 바이트는 부르는 쪽이 들고 있다가 [`SmfPlay::step`] 마다 같은 것을 넘긴다
#[derive(Clone, Debug)]
pub struct SmfPlay {
    tracks: [Track; MAX_TRACKS],
    nt: usize,
    /// 4분음표 하나의 틱 수 (SMPTE 형식이면 1초의 틱 수, 그때 `tempo` 는 1,000,000 고정)
    div: u64,
    /// 4분음표 하나의 마이크로초 (FF 51, 처음 120 BPM)
    tempo: u64,
    smpte: bool,
    /// 지금 틱
    tick: u64,
    /// 다음 이벤트까지 쌓인 시간 (단위: 1 / (표본율 · div · 1,000,000) 초)
    acc: u64,
    /// 곡이 시작한 뒤 흐른 표본 수
    played: u64,
}

fn be16(d: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*d.get(at)?, *d.get(at + 1)?]))
}

fn be32(d: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes([*d.get(at)?, *d.get(at + 1)?, *d.get(at + 2)?, *d.get(at + 3)?]))
}

/// 가변 길이 수 (7비트씩, 최대 4바이트)
fn varlen(d: &[u8], pos: &mut usize, end: usize) -> Option<u64> {
    let mut v = 0u64;
    for _ in 0..4 {
        if *pos >= end {
            return None;
        }
        let b = d[*pos];
        *pos += 1;
        v = (v << 7) | u64::from(b & 0x7F);
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    Some(v)
}

/// 채널 메시지의 데이터 바이트 수 (상태 바이트 위 4비트)
fn data_len(st: u8) -> usize {
    match st & 0xF0 {
        0xC0 | 0xD0 => 1,
        _ => 2,
    }
}

impl SmfPlay {
    /// 곡을 연다. RIFF 로 싼 RMID 도 안의 `MThd` 부터 찾아 연다
    pub fn new(d: &[u8]) -> Result<Self, SmfError> {
        let start = d.windows(4).take(64).position(|w| w == b"MThd").ok_or(SmfError::NotSmf)?;
        let hl = be32(d, start + 4).ok_or(SmfError::NotSmf)? as usize;
        let ntrk = usize::from(be16(d, start + 10).ok_or(SmfError::NotSmf)?);
        let division = be16(d, start + 12).ok_or(SmfError::NotSmf)?;
        let (div, smpte) = if division & 0x8000 != 0 {
            // SMPTE: 위 바이트 = −(초당 프레임), 아래 = 프레임당 틱
            let fps = u64::from((-(division as i16 >> 8)) as u16 & 0xFF);
            (fps.max(1) * u64::from(division & 0xFF).max(1), true)
        } else {
            (u64::from(division).max(1), false)
        };
        let mut p = Self { tracks: [Track::default(); MAX_TRACKS], nt: 0, div, tempo: 500_000, smpte, tick: 0, acc: 0, played: 0 };
        let mut at = start + 8 + hl;
        while p.nt < MAX_TRACKS.min(ntrk.max(1)) && at + 8 <= d.len() {
            let len = be32(d, at + 4).unwrap_or(0) as usize;
            let body = at + 8;
            let end = body.saturating_add(len).min(d.len());
            if &d[at..at + 4] == b"MTrk" {
                let mut t = Track { pos: body, end, next: None, run: 0 };
                t.next = varlen(d, &mut t.pos, t.end);
                p.tracks[p.nt] = t;
                p.nt += 1;
            }
            at = end;
        }
        if p.nt == 0 {
            return Err(SmfError::NoTracks);
        }
        Ok(p)
    }

    /// 곡이 끝났나 (모든 트랙이 끝)
    pub fn done(&self) -> bool {
        self.tracks[..self.nt].iter().all(|t| t.next.is_none())
    }

    /// 곡이 시작한 뒤 흐른 표본 수
    pub fn played(&self) -> u64 {
        self.played
    }

    /// 한 틱의 값 (시간 단위로)
    fn tick_cost(&self, rate: u64) -> u64 {
        let tempo = if self.smpte { 1_000_000 } else { self.tempo };
        tempo * rate
    }

    /// 다음 이벤트를 가진 트랙 (틱이 같으면 앞 트랙 먼저 — 형식 1 에서 템포 트랙이 먼저)
    fn next_track(&self) -> Option<(usize, u64)> {
        let mut best: Option<(usize, u64)> = None;
        for (i, t) in self.tracks[..self.nt].iter().enumerate() {
            if let Some(n) = t.next
                && best.is_none_or(|(_, b)| n < b)
            {
                best = Some((i, n));
            }
        }
        best
    }

    /// `n` 표본만큼 시간을 보내며 그 사이에 때가 된 메시지를 `emit(창 안 표본 자리, 메시지)` 로 내준다 (`rate` = 표본율).
    /// 메시지는 상태 바이트까지 붙인 완전한 꼴 (시스템 익스클루시브는 `F0 … F7`)
    pub fn step(&mut self, d: &[u8], n: u32, rate: u32, emit: &mut dyn FnMut(u32, &[u8])) {
        let unit = self.div * 1_000_000; // 표본 하나 = unit
        let start_acc = self.acc;
        self.acc += u64::from(n) * unit;
        let rate = u64::from(rate.max(1));
        while let Some((ti, at)) = self.next_track() {
            let cost = (at - self.tick) * self.tick_cost(rate);
            if cost >= self.acc {
                break; // 창 끝과 같은 시각이면 다음 창의 0 번 표본
            }
            self.acc -= cost;
            self.tick = at;
            // 창 안 자리 = (창 시작 때 쌓여 있던 것 + 이번 창 몫 − 남은 것) / unit − 창 시작 때 쌓여 있던 몫
            let used = (start_acc + u64::from(n) * unit - self.acc).saturating_sub(start_acc);
            let off = ((used / unit) as u32).min(n.saturating_sub(1));
            self.event(d, ti, off, emit);
        }
        if self.done() {
            self.acc = 0;
        }
        self.played += u64::from(n);
    }

    /// 트랙 `ti` 의 이벤트 하나를 읽어 처리하고 다음 이벤트 틱을 읽어 둔다
    fn event(&mut self, d: &[u8], ti: usize, off: u32, emit: &mut dyn FnMut(u32, &[u8])) {
        let mut t = self.tracks[ti];
        let mut ok = t.pos < t.end;
        if ok {
            let mut st = d[t.pos];
            if st < 0x80 {
                st = t.run; // 달리는 상태: 상태 바이트 없이 데이터부터
            } else {
                t.pos += 1;
            }
            match st {
                0xFF => {
                    let ty = d.get(t.pos).copied().unwrap_or(0x2F);
                    t.pos += 1;
                    let len = varlen(d, &mut t.pos, t.end).unwrap_or(0) as usize;
                    let body = t.pos;
                    t.pos = t.pos.saturating_add(len).min(t.end);
                    match ty {
                        0x51 if len >= 3 && body + 3 <= d.len() => {
                            self.tempo = (u64::from(d[body]) << 16 | u64::from(d[body + 1]) << 8 | u64::from(d[body + 2])).max(1);
                        }
                        0x2F => ok = false,
                        _ => {}
                    }
                }
                0xF0 | 0xF7 => {
                    let len = varlen(d, &mut t.pos, t.end).unwrap_or(0) as usize;
                    let end = t.pos.saturating_add(len).min(t.end);
                    let mut buf = [0u8; 512];
                    let mut k = 0;
                    if st == 0xF0 {
                        buf[0] = 0xF0;
                        k = 1;
                    }
                    let body = &d[t.pos..end];
                    if k + body.len() <= buf.len() {
                        buf[k..k + body.len()].copy_from_slice(body);
                        emit(off, &buf[..k + body.len()]);
                    }
                    t.pos = end;
                }
                0x80..=0xEF => {
                    t.run = st;
                    let n = data_len(st);
                    if t.pos + n <= t.end {
                        let mut m = [st, 0, 0];
                        m[1..=n].copy_from_slice(&d[t.pos..t.pos + n]);
                        t.pos += n;
                        emit(off, &m[..=n]);
                    } else {
                        ok = false;
                    }
                }
                _ => ok = false, // 모르는 바이트: 이 트랙은 여기까지
            }
        }
        t.next = if ok { varlen(d, &mut t.pos, t.end).map(|dt| self.tick + dt) } else { None };
        self.tracks[ti] = t;
    }
}

/// 연주를 멈출 때 기기에 보내는 말: 16 채널 모두 서스테인 떼기(CC 64 = 0)·모든 소리 끄기(CC 120)·모든 음 끄기(CC 123)
pub fn all_off(emit: &mut dyn FnMut(&[u8])) {
    for ch in 0..16u8 {
        emit(&[0xB0 | ch, 64, 0]);
        emit(&[0xB0 | ch, 120, 0]);
        emit(&[0xB0 | ch, 123, 0]);
    }
}

/// 곡이 바꿔 둔 채널 상태를 처음으로 (채널마다 피치 벤드 가운데 · CC121 모든 컨트롤러 리셋) — 파일 연주를 멈출 때 [`all_off`] 뒤에.
/// 다음 곡이나 MSX 곡이 앞 곡의 벤드·모듈레이션·익스프레션을 물려받지 않게 (2026-12-13 점검 12번)
pub fn reset_ctl(emit: &mut dyn FnMut(&[u8])) {
    for ch in 0..16u8 {
        emit(&[0xE0 | ch, 0x00, 0x40]);
        emit(&[0xB0 | ch, 121, 0]);
    }
}

/// 새 곡을 틀기 전에 음원을 처음으로: GM System On (`mt32` 면 MT-32 리셋). 앞 곡이 바꾼 피치 벤드 폭(RPN 0)·음색·파트 설정은
/// [`reset_ctl`] 로 안 돌아간다 — 2026-12-13 실기: 앞 곡이 폭을 12 반음으로 두어 다음 곡의 색소폰이 옥타브씩 튐.
/// 음원이 리셋을 마칠 때까지 (XV-3080 약 0.3 초) 곡을 시작하지 말 것
pub fn song_reset(mt32: bool, emit: &mut dyn FnMut(&[u8])) {
    if mt32 {
        emit(&[0xF0, 0x41, 0x10, 0x16, 0x12, 0x7F, 0x00, 0x00, 0x00, 0x01, 0xF7]);
    } else {
        emit(&[0xF0, 0x7E, 0x7F, 0x09, 0x01, 0xF7]);
    }
}


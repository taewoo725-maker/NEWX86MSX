// made in Kim.T.W. 수정일 : 2026-12-19
//! I2C 터치패드의 순수한 부분 — 보고서 설명자 풀기, 입력 보고 거르기·풀기, 코어 사이 넘김 칸 (호스트에서 시험).
//!
//! 레지스터를 만지는 쪽은 `uefi::i2ctp`. 2026-12-18: 읽기를 IO 코어로 옮기면서 여기로 나눴다.
//! - [`Hand`]: 장치(`I2cTp`)를 지금 어느 코어가 쥐는지 (메인 → 맡김 → IO, IO 코어가 끝나면 다시 메인).
//! - [`Share`]: IO 코어가 쌓은 이동량·단추를 메인이 **기다리지 않고** 가져가는 칸 (원자값만).
//! - [`StatBox`]: 읽는 쪽이 공개하는 통계 (시험판 기록용).

use core::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};

/// 보고서 설명자에서 찾은 상대 마우스 위치 (9.0.23 `parse_rdesc` 의 `HidMouse`)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct TpMap {
    pub ok: bool,
    pub rid: u8,
    pub bpos: [i32; 3],
    pub xpos: i32,
    pub xsz: i32,
    pub ypos: i32,
    pub ysz: i32,
    pub wpos: i32,
    pub wsz: i32,
    pub rel: bool,
}

/// 보고서 설명자 풀기 (9.0.23 `parse_rdesc`)
pub fn parse_rdesc(rd: &[u8]) -> TpMap {
    let mut hm = TpMap { bpos: [-1; 3], xpos: -1, ypos: -1, wpos: -1, ..Default::default() };
    let (mut up, mut rsz, mut rcnt, mut rid) = (0u32, 0i32, 0i32, 0usize);
    let mut us = [0u32; 16];
    let mut nus = 0usize;
    let (mut umin, mut _umax) = (-1i32, -1i32);
    let mut hbits = [0i32; 256];
    let mut i = 0usize;
    while i < rd.len() {
        let b = rd[i];
        if b == 0xFE {
            i += 3 + if i + 1 < rd.len() { usize::from(rd[i + 1]) } else { 0 };
            continue;
        }
        let mut sz = usize::from(b & 3);
        if sz == 3 {
            sz = 4;
        }
        let (ty, tag) = ((b >> 2) & 3, b >> 4);
        let mut v = 0u32;
        for k in 0..sz {
            if i + 1 + k < rd.len() {
                v |= u32::from(rd[i + 1 + k]) << (8 * k);
            }
        }
        i += 1 + sz;
        if ty == 1 {
            match tag {
                0 => up = v,
                7 => rsz = v as i32,
                8 => rid = (v & 255) as usize,
                9 => rcnt = v as i32,
                _ => {}
            }
        } else if ty == 2 {
            if tag == 0 && nus < 16 {
                us[nus] = v;
                nus += 1;
            } else if tag == 1 {
                umin = v as i32;
            } else if tag == 2 {
                _umax = v as i32;
            }
        } else if ty == 0 {
            if tag == 8 {
                // Input
                for e in 0..rcnt.clamp(0, 1024) {
                    // 32 바이트 보고에 1024 칸 넘게는 안 들어간다 (깨진 설명자에서 오래 돌지 않게)
                    let u = if nus > 0 { us[if (e as usize) < nus { e as usize } else { nus - 1 }] } else if umin >= 0 { (umin + e) as u32 } else { 0 };
                    let pos = hbits[rid].saturating_add(e.saturating_mul(rsz));
                    if v & 1 == 0 && (!hm.ok || usize::from(hm.rid) == rid) {
                        if up == 9 && (1..=3).contains(&u) && rsz == 1 {
                            hm.bpos[(u - 1) as usize] = pos;
                        } else if up == 1 && u == 0x30 {
                            (hm.xpos, hm.xsz, hm.rel, hm.rid) = (pos, rsz, v & 4 != 0, rid as u8);
                        } else if up == 1 && u == 0x31 {
                            (hm.ypos, hm.ysz) = (pos, rsz);
                        } else if up == 1 && u == 0x38 {
                            (hm.wpos, hm.wsz) = (pos, rsz);
                        }
                    }
                }
                hbits[rid] = hbits[rid].saturating_add(rcnt.saturating_mul(rsz));
                if hm.xpos >= 0 && hm.ypos >= 0 && hm.rel && !hm.ok {
                    hm.ok = true;
                }
            }
            if matches!(tag, 8..=0xC) {
                nus = 0;
                umin = -1;
                _umax = -1;
            }
        }
    }
    hm
}

/// 비트 자리 `pos` 부터 `sz` 비트 (부호 있음이면 늘림)
pub fn get_bits(b: &[u8], pos: i32, sz: i32, sgn: bool) -> i32 {
    let mut v = 0u32;
    for i in 0..sz.clamp(0, 32) {
        let Ok(p) = usize::try_from(pos + i) else { continue };
        if b.get(p >> 3).is_some_and(|&x| (x >> (p & 7)) & 1 != 0) {
            v |= 1 << i;
        }
    }
    if sgn && sz < 32 && sz > 0 && (v >> (sz - 1)) & 1 != 0 {
        v |= !0u32 << sz;
    }
    v as i32
}

/// 읽기가 어디서 걸러지는지 (시험판 기록용)
#[derive(Clone, Copy, Default, Debug, PartialEq, Eq)]
pub struct Stat {
    /// 읽으려 한 횟수, 그 가운데 INT 선이 "보고 있음"이 아니어서 안 읽은 횟수
    pub polls: u32,
    pub idle: u32,
    /// 받은 보고 수, 읽기 실패 수
    pub reports: u32,
    pub errors: u32,
    /// 읽었지만 길이가 이상해 버림, 앞과 같아 버림 (GPIO 없을 때), 다른 보고 번호
    pub short: u32,
    pub same: u32,
    pub other: u32,
    /// 쌓은 이동량의 크기 합, 마지막으로 읽은 앞 8 바이트(버린 것 포함)
    pub moved: u32,
    pub last: [u8; 8],
    /// 한 번 읽기에 걸린 가장 긴 시간 (TSC 천 단위 — 메인이 읽을 때는 메인 코어가 기다린 시간, IO 코어는 읽기 시작~끝)
    pub max_kt: u32,
    /// IO 코어 한 걸음(`io_step`)에 걸린 가장 긴 시간 (TSC 천 단위)
    pub max_step_kt: u32,
    /// INT 선: 핀 번호, 극성, 핀 레지스터 값 (GPIO 를 안 쓰면 `None`)
    pub pin: i32,
    pub pol: i32,
    pub reg: Option<u32>,
    /// 지금 읽는 쪽이 IO 코어인가, 그 주기 (마이크로초 — INT 선을 볼 때는 선 살피는 주기)
    pub io: bool,
    pub period_us: u32,
}

/// 입력 보고 하나를 거르고 풀기 (9.0.23 `tp_read_one` 의 읽은 뒤 부분)
#[derive(Clone, Copy)]
pub struct Filter {
    pub map: TpMap,
    pub maxin: usize,
    prev: [u8; 32],
    prev_ok: bool,
}

impl Filter {
    pub fn new(map: TpMap, maxin: usize) -> Self {
        Self { map, maxin: maxin.min(32), prev: [0; 32], prev_ok: false }
    }

    /// 읽은 `b` (앞 2 바이트 = 길이, 그다음 보고 번호·자료). `gpio` = INT 선을 보고 읽었음 (아니면 앞과 같은 보고를 버림).
    /// 새 보고면 `Some((dx, dy, 휠, 단추))` — 마우스 보고 번호가 아니면 이동 0·단추 `None`.
    pub fn take(&mut self, b: &[u8; 32], gpio: bool, s: &mut Stat) -> Option<(i32, i32, i32, Option<u8>)> {
        s.last.copy_from_slice(&b[..8]);
        let len = usize::from(b[0]) | (usize::from(b[1]) << 8);
        if len < 3 || len > self.maxin {
            s.short = s.short.wrapping_add(1);
            return None;
        }
        if !gpio {
            let same = self.prev_ok && b[..len] == self.prev[..len];
            self.prev = *b;
            self.prev_ok = true;
            if same {
                s.same = s.same.wrapping_add(1);
                return None;
            }
        }
        s.reports = s.reports.wrapping_add(1);
        if !self.map.ok || b[2] != self.map.rid {
            if self.map.ok {
                s.other = s.other.wrapping_add(1);
            }
            return Some((0, 0, 0, None));
        }
        let d = &b[3..];
        let m = &self.map;
        let (x, y) = (get_bits(d, m.xpos, m.xsz, true), get_bits(d, m.ypos, m.ysz, true));
        s.moved = s.moved.wrapping_add(x.unsigned_abs().wrapping_add(y.unsigned_abs()));
        let w = if m.wpos >= 0 { get_bits(d, m.wpos, m.wsz, true) } else { 0 };
        let mut bt = 0u8;
        for (k, &p) in m.bpos.iter().enumerate() {
            if p >= 0 {
                bt |= (get_bits(d, p, 1, false) as u8 & 1) << k;
            }
        }
        Some((x, y, w, Some(bt)))
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// 코어 사이 넘김

/// 메인이 쥠 (장치가 없거나 IO 코어가 없음 — 메인이 프레임마다 한 번 읽음)
pub const OWN_MAIN: u8 = 0;
/// 메인이 맡겼다 — IO 코어가 다음 걸음에 집어 감
pub const OWN_POSTED: u8 = 1;
/// IO 코어가 쥠 (메인은 장치를 만지지 않고 [`Share`] 만 본다)
pub const OWN_IO: u8 = 2;

/// 장치를 어느 코어가 쥐는지. 장치 칸은 이 상태가 말하는 한쪽만 만진다 (메인 = `OWN_MAIN`, IO = `OWN_IO`).
/// 넘김은 모두 compare_exchange(AcqRel) — 앞 쪽이 장치에 쓴 것이 뒤 쪽에 보이고, 두 코어가 같이 쥐는 때가 없다.
pub struct Hand {
    state: AtomicU8,
    /// IO 코어 고리가 돌고 있다 (걸음마다 켜고, 고리가 끝나면 끔)
    live: AtomicBool,
}

impl Default for Hand {
    fn default() -> Self {
        Self::new()
    }
}

impl Hand {
    pub const fn new() -> Self {
        Self { state: AtomicU8::new(OWN_MAIN), live: AtomicBool::new(false) }
    }

    pub fn owner(&self) -> u8 {
        self.state.load(Ordering::Acquire)
    }

    /// IO 코어: 걸음마다. `true` 면 이 걸음 동안 IO 코어가 장치를 쥔다.
    pub fn io_enter(&self) -> bool {
        self.live.store(true, Ordering::Release);
        match self.state.load(Ordering::Acquire) {
            OWN_IO => true,
            OWN_POSTED => self.state.compare_exchange(OWN_POSTED, OWN_IO, Ordering::AcqRel, Ordering::Acquire).is_ok(),
            _ => false,
        }
    }

    /// IO 코어: 고리가 끝날 때 (컨트롤러를 펌웨어에 돌려주기 전). 장치를 메인에 돌려준다 — 이 뒤로 IO 코어는 장치를 만지지 않는다.
    pub fn io_exit(&self) {
        self.live.store(false, Ordering::Release);
        let _ = self.state.compare_exchange(OWN_IO, OWN_MAIN, Ordering::AcqRel, Ordering::Acquire);
        let _ = self.state.compare_exchange(OWN_POSTED, OWN_MAIN, Ordering::AcqRel, Ordering::Acquire);
    }

    /// 메인: 프레임마다. `true` 면 이 프레임에 메인이 장치를 직접 읽어도 된다 (IO 코어가 없을 때).
    /// IO 코어가 돌고 있으면 장치를 맡기고 `false`. 맡겼는데 IO 코어가 끝났으면 되찾는다.
    pub fn main_turn(&self) -> bool {
        match self.state.load(Ordering::Acquire) {
            OWN_MAIN => {
                if self.live.load(Ordering::Acquire) {
                    let _ = self.state.compare_exchange(OWN_MAIN, OWN_POSTED, Ordering::AcqRel, Ordering::Acquire);
                    false
                } else {
                    true
                }
            }
            OWN_POSTED if !self.live.load(Ordering::Acquire) => self.state.compare_exchange(OWN_POSTED, OWN_MAIN, Ordering::AcqRel, Ordering::Acquire).is_ok(),
            _ => false,
        }
    }
}

fn add_sat(a: &AtomicI32, v: i32) {
    if v != 0 {
        let _ = a.try_update(Ordering::AcqRel, Ordering::Acquire, |o| Some(o.saturating_add(v)));
    }
}

/// IO 코어 → 메인: 쌓인 이동량·단추. 메인은 [`take`](Self::take) 로 가져가며 기다리지 않는다 (원자 바꾸기만).
pub struct Share {
    dx: AtomicI32,
    dy: AtomicI32,
    dz: AtomicI32,
    /// 지금 단추, 지난 `take` 뒤로 한 번이라도 눌린 단추 (프레임보다 짧은 누름도 한 프레임은 보이게)
    now: AtomicU8,
    seen: AtomicU8,
}

impl Default for Share {
    fn default() -> Self {
        Self::new()
    }
}

impl Share {
    pub const fn new() -> Self {
        Self { dx: AtomicI32::new(0), dy: AtomicI32::new(0), dz: AtomicI32::new(0), now: AtomicU8::new(0), seen: AtomicU8::new(0) }
    }

    /// IO 코어: 보고 하나 (단추 `None` = 이동만, 단추는 그대로)
    pub fn push(&self, dx: i32, dy: i32, dz: i32, btn: Option<u8>) {
        add_sat(&self.dx, dx);
        add_sat(&self.dy, dy);
        add_sat(&self.dz, dz);
        if let Some(b) = btn {
            self.seen.fetch_or(b, Ordering::AcqRel);
            self.now.store(b, Ordering::Release);
        }
    }

    /// 메인: 쌓인 (dx, dy, 휠, 단추)를 가져가고 비운다. 단추 = 지금 눌림 ∪ 지난번 뒤로 눌렸던 것.
    pub fn take(&self) -> (i32, i32, i32, u8) {
        let seen = self.seen.swap(0, Ordering::AcqRel);
        let b = self.now.load(Ordering::Acquire) | seen;
        (self.dx.swap(0, Ordering::AcqRel), self.dy.swap(0, Ordering::AcqRel), self.dz.swap(0, Ordering::AcqRel), b)
    }

    /// 쥐는 쪽이 바뀔 때 단추를 놓음으로 (이동량은 남겨 둠)
    pub fn release_buttons(&self) {
        self.now.store(0, Ordering::Release);
    }
}

const SN: usize = 18;

/// 읽는 쪽이 공개하는 [`Stat`] (시험판 기록용 — 칸마다 따로라 칸 사이가 조금 어긋날 수 있음)
pub struct StatBox {
    a: [AtomicU32; SN],
}

impl Default for StatBox {
    fn default() -> Self {
        Self::new()
    }
}

impl StatBox {
    pub const fn new() -> Self {
        Self { a: [const { AtomicU32::new(0) }; SN] }
    }

    pub fn store(&self, s: &Stat) {
        let v: [u32; SN] = [
            s.polls,
            s.idle,
            s.reports,
            s.errors,
            s.short,
            s.same,
            s.other,
            s.moved,
            u32::from_le_bytes([s.last[0], s.last[1], s.last[2], s.last[3]]),
            u32::from_le_bytes([s.last[4], s.last[5], s.last[6], s.last[7]]),
            s.max_kt,
            s.max_step_kt,
            s.pin as u32,
            s.pol as u32,
            s.reg.unwrap_or(0),
            u32::from(s.reg.is_some()) | u32::from(s.io) << 1,
            s.period_us,
            0,
        ];
        for (a, v) in self.a.iter().zip(v) {
            a.store(v, Ordering::Relaxed);
        }
    }

    pub fn load(&self) -> Stat {
        let g = |i: usize| self.a[i].load(Ordering::Relaxed);
        let (l0, l1) = (g(8).to_le_bytes(), g(9).to_le_bytes());
        Stat {
            polls: g(0),
            idle: g(1),
            reports: g(2),
            errors: g(3),
            short: g(4),
            same: g(5),
            other: g(6),
            moved: g(7),
            last: [l0[0], l0[1], l0[2], l0[3], l1[0], l1[1], l1[2], l1[3]],
            max_kt: g(10),
            max_step_kt: g(11),
            pin: g(12) as i32,
            pol: g(13) as i32,
            reg: (g(15) & 1 != 0).then(|| g(14)),
            io: g(15) & 2 != 0,
            period_us: g(16),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 흔한 상대 마우스 설명자: 보고 번호 1, 단추 3 개(1 비트씩)+5 비트 채움, X·Y·휠 8 비트 상대
    const RDESC: [u8; 52] = [
        0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0x85, 0x01, 0x09, 0x01, 0xA1, 0x00, 0x05, 0x09, 0x19, 0x01, 0x29, 0x03, 0x15, 0x00, 0x25, 0x01, 0x95, 0x03, 0x75, 0x01,
        0x81, 0x02, 0x95, 0x01, 0x75, 0x05, 0x81, 0x03, 0x05, 0x01, 0x09, 0x30, 0x09, 0x31, 0x09, 0x38, 0x15, 0x81, 0x25, 0x7F, 0x75, 0x08, 0x95, 0x03, 0x81, 0x06,
    ];

    fn rep(rid: u8, btn: u8, x: i8, y: i8, w: i8) -> [u8; 32] {
        let mut b = [0u8; 32];
        b[..7].copy_from_slice(&[7, 0, rid, btn, x as u8, y as u8, w as u8]);
        b
    }

    #[test]
    fn rdesc_mouse_map() {
        let m = parse_rdesc(&RDESC);
        assert!(m.ok && m.rel);
        assert_eq!(m.rid, 1);
        assert_eq!(m.bpos, [0, 1, 2]);
        assert_eq!((m.xpos, m.xsz, m.ypos, m.ysz, m.wpos, m.wsz), (8, 8, 16, 8, 24, 8));
    }

    #[test]
    fn rdesc_garbage_no_panic() {
        // 깨진 설명자(길이 넘침·큰 개수)에도 멈추지 않고 "마우스 아님"
        let m = parse_rdesc(&[0x85, 0xFF, 0x95, 0xFF, 0x75, 0xFF, 0x81, 0x02, 0xFE, 0x40, 0x03]);
        assert!(!m.ok);
        let _ = parse_rdesc(&[0x97, 0xFF, 0xFF, 0xFF, 0x7F, 0x77, 0xFF, 0xFF, 0xFF, 0x7F, 0x81, 0x02, 0x81, 0x02]);
    }

    #[test]
    fn bits_signed() {
        assert_eq!(get_bits(&[0xFF], 0, 8, true), -1);
        assert_eq!(get_bits(&[0xFF], 0, 8, false), 255);
        assert_eq!(get_bits(&[0x80, 0x01], 7, 2, false), 3);
        assert_eq!(get_bits(&[0x00], 100, 8, true), 0); // 넘어선 자리
        assert_eq!(get_bits(&[0xFF], -4, 8, false), 0xF0); // 음수 자리는 0 비트로
    }

    #[test]
    fn filter_decode_and_drop() {
        let mut f = Filter::new(parse_rdesc(&RDESC), 8);
        let mut s = Stat::default();
        assert_eq!(f.take(&rep(1, 1, 5, -3, 1), true, &mut s), Some((5, -3, 1, Some(1))));
        // INT 선을 보고 읽으면 같은 보고도 받음
        assert_eq!(f.take(&rep(1, 1, 5, -3, 1), true, &mut s), Some((5, -3, 1, Some(1))));
        // 짧은 것·긴 것 버림
        let mut z = [0u8; 32];
        assert_eq!(f.take(&z, true, &mut s), None);
        z[0] = 40;
        assert_eq!(f.take(&z, true, &mut s), None);
        assert_eq!(s.short, 2);
        // 다른 보고 번호: 보고로 세지만 움직임·단추 없음
        assert_eq!(f.take(&rep(3, 1, 9, 9, 0), true, &mut s), Some((0, 0, 0, None)));
        assert_eq!((s.reports, s.other), (3, 1));
        // INT 선 없이: 앞과 같은 것은 버림
        let mut g = Filter::new(parse_rdesc(&RDESC), 8);
        assert!(g.take(&rep(1, 0, 1, 1, 0), false, &mut s).is_some());
        assert_eq!(g.take(&rep(1, 0, 1, 1, 0), false, &mut s), None);
        assert!(g.take(&rep(1, 0, 2, 1, 0), false, &mut s).is_some());
        assert_eq!(s.same, 1);
    }

    #[test]
    fn share_accumulates_and_keeps_clicks() {
        let sh = Share::new();
        sh.push(3, 4, 0, Some(0));
        sh.push(-1, 2, 1, None);
        assert_eq!(sh.take(), (2, 6, 1, 0));
        assert_eq!(sh.take(), (0, 0, 0, 0));
        // 프레임 사이 짧은 누름: 누름·뗌이 다 지나도 한 번은 보인다
        sh.push(0, 0, 0, Some(1));
        sh.push(0, 0, 0, Some(0));
        assert_eq!(sh.take().3, 1);
        assert_eq!(sh.take().3, 0);
        // 누르고 있으면 계속
        sh.push(0, 0, 0, Some(2));
        assert_eq!(sh.take().3, 2);
        assert_eq!(sh.take().3, 2);
        sh.release_buttons();
        assert_eq!(sh.take().3, 0);
    }

    #[test]
    fn share_saturates_no_wrap() {
        let sh = Share::new();
        sh.push(i32::MAX, i32::MIN, 0, None);
        sh.push(10, -10, 0, None);
        assert_eq!(sh.take(), (i32::MAX, i32::MIN, 0, 0));
    }

    #[test]
    fn share_threads_no_loss() {
        // IO 코어(쓰기)와 메인(가져가기)이 같이 돌아도 이동량이 사라지지 않는다
        let sh = std::sync::Arc::new(Share::new());
        let w = sh.clone();
        let h = std::thread::spawn(move || {
            for _ in 0..100_000 {
                w.push(1, -2, 1, Some(0));
            }
        });
        let mut sum = (0i64, 0i64, 0i64);
        loop {
            let done = h.is_finished();
            let (x, y, z, _) = sh.take();
            sum = (sum.0 + i64::from(x), sum.1 + i64::from(y), sum.2 + i64::from(z));
            if done {
                break;
            }
        }
        h.join().unwrap();
        let (x, y, z, _) = sh.take();
        sum = (sum.0 + i64::from(x), sum.1 + i64::from(y), sum.2 + i64::from(z));
        assert_eq!(sum, (100_000, -200_000, 100_000));
    }

    #[test]
    fn hand_flow() {
        let h = Hand::new();
        // IO 코어 없음: 메인이 읽는다
        assert!(h.main_turn());
        // io_enter 가 한 번 돌면 live — 메인이 맡김
        let h = Hand::new();
        assert!(h.main_turn());
        assert!(!h.io_enter()); // 아직 맡기지 않음
        assert!(!h.main_turn()); // 맡김
        assert_eq!(h.owner(), OWN_POSTED);
        assert!(!h.main_turn()); // 맡긴 뒤엔 메인이 안 만짐
        assert!(h.io_enter());
        assert_eq!(h.owner(), OWN_IO);
        assert!(!h.main_turn());
        // IO 코어가 끝나면 메인에 돌아옴
        h.io_exit();
        assert_eq!(h.owner(), OWN_MAIN);
        assert!(h.main_turn());
    }

    #[test]
    fn hand_posted_then_io_gone() {
        let h = Hand::new();
        assert!(!h.io_enter());
        assert!(!h.main_turn()); // 맡김
        h.io_exit(); // 집어 가기 전에 IO 코어가 끝남 → 되돌림
        assert_eq!(h.owner(), OWN_MAIN);
        assert!(h.main_turn());
        // 맡김이 IO 끝남 뒤에 늦게 들어간 경우: 다음 프레임에 되찾음
        let h = Hand::new();
        assert!(!h.io_enter());
        h.live.store(false, Ordering::Release);
        h.state.store(OWN_POSTED, Ordering::Release);
        assert!(h.main_turn());
        assert_eq!(h.owner(), OWN_MAIN);
    }

    #[test]
    fn hand_threads_never_both() {
        // 두 쪽이 같은 때에 쥐는 일이 없는지: 쥔 동안 칸을 표시해 겹치면 실패
        use std::sync::Arc;
        use std::sync::atomic::AtomicU32;
        let h = Arc::new(Hand::new());
        let busy = Arc::new(AtomicU32::new(0));
        let (h2, b2) = (h.clone(), busy.clone());
        let io = std::thread::spawn(move || {
            let mut got = 0u32;
            for i in 0..200_000u32 {
                if h2.io_enter() {
                    assert_eq!(b2.swap(1, Ordering::AcqRel), 0);
                    got += 1;
                    b2.store(0, Ordering::Release);
                }
                if i % 50_000 == 49_999 {
                    h2.io_exit();
                }
            }
            h2.io_exit();
            got
        });
        let mut main = 0u32;
        while !io.is_finished() {
            if h.main_turn() {
                assert_eq!(busy.swap(2, Ordering::AcqRel), 0);
                main += 1;
                busy.store(0, Ordering::Release);
            }
        }
        let got = io.join().unwrap();
        assert!(got > 0);
        let _ = main;
        assert!(h.main_turn()); // 끝나면 메인 것
    }

    #[test]
    fn statbox_roundtrip() {
        let b = StatBox::new();
        let s = Stat { polls: 7, idle: 3, reports: 2, errors: 1, short: 4, same: 5, other: 6, moved: 99, last: [1, 2, 3, 4, 5, 6, 7, 8], max_kt: 11, max_step_kt: 12, pin: -1, pol: 2, reg: Some(0xABCD), io: true, period_us: 4000 };
        b.store(&s);
        assert_eq!(b.load(), s);
        let s2 = Stat { reg: None, pin: 89, ..s };
        b.store(&s2);
        assert_eq!(b.load(), s2);
    }
}

// made in Kim.T.W. 수정일 : 2026-12-30
//! HID 보고 서술자 해석(게임패드·조이스틱·그 밖의 HID 입력) + Xbox 360 유선 패드 보고. 계산만 한다.
//!
//! 보고 서술자는 "이 보고의 몇 번째 비트가 무슨 값인가"를 적은 작은 언어다. 여기서는 **입력(Input) 필드**만 뽑아
//! 단추(페이지 9)·축(페이지 1: X Y Z Rx Ry Rz 슬라이더 다이얼)·모자(Hat) 위치를 기억해 두고,
//! 들어오는 보고마다 [`PadState`] 로 바꿔 준다. 짧은 항목만 지원한다(긴 항목은 실제 장치에서 거의 안 씀).

/// 한 입력 필드.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Field {
    /// 보고 번호(0 = 번호 없음)
    pub id: u8,
    pub page: u16,
    pub usage: u16,
    /// 보고 안 비트 위치(번호 바이트 제외, 0부터)
    pub bit_off: u32,
    pub bits: u8,
    pub lmin: i32,
    pub lmax: i32,
}

pub const MAX_FIELDS: usize = 48;

/// 장치 종류(맨 바깥 컬렉션의 용도).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kind {
    #[default]
    Other,
    Pointer,
    Mouse,
    Joystick,
    Gamepad,
    Keyboard,
}

/// 해석한 보고 구조.
#[derive(Debug, Clone, Copy)]
pub struct ReportMap {
    pub fields: [Field; MAX_FIELDS],
    pub n: usize,
    pub kind: Kind,
    /// 보고 번호를 쓰는 장치인가(첫 바이트가 번호)
    pub uses_ids: bool,
    /// 입력 보고 한 개의 최대 바이트 수(번호 바이트 포함)
    pub max_report_bytes: usize,
}

impl Default for ReportMap {
    fn default() -> Self {
        Self { fields: [Field::default(); MAX_FIELDS], n: 0, kind: Kind::Other, uses_ids: false, max_report_bytes: 0 }
    }
}

/// 한 번 해석한 패드 상태.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PadState {
    /// 단추 비트(1번 단추 = 비트 0, 32개까지)
    pub buttons: u32,
    /// 축: [X, Y, Z, Rx, Ry, Rz, 슬라이더, 다이얼] — 각각 -32768..=32767 로 맞춤
    pub axes: [i16; 8],
    /// 모자: 0 = 중립, 1 = 위, 2 = 오른쪽 위, 3 = 오른쪽 … 8 = 왼쪽 위(시계 방향)
    pub hat: u8,
    /// 9.0.23 방식으로 푼 조이스틱 비트(`hidpad::PAD_*`: 0~5 포트 값 · 6 Start · 7 Select, 8~11 앞 단추 넷 `hidpad::FACE_*`). -1 = 풀지 못함. 읽는 쪽(IO 코어)이 채운다 — [`ReportMap::decode`] 는 0.
    pub joy: i16,
    /// 몇 번째 패드인가 (같은 컨트롤러의 패드는 최대 둘: 0 첫째 · 1 둘째 — 읽는 쪽이 채움)
    pub idx: u8,
}

fn signed(v: u32, bits: u8) -> i32 {
    if bits >= 32 {
        return v as i32;
    }
    let sh = 32 - u32::from(bits);
    ((v << sh) as i32) >> sh
}

fn item_value(data: &[u8], signed_val: bool) -> i32 {
    let mut v = 0u32;
    for (i, &b) in data.iter().enumerate() {
        v |= u32::from(b) << (8 * i);
    }
    if signed_val && !data.is_empty() {
        signed(v, (data.len() * 8) as u8)
    } else {
        v as i32
    }
}

impl ReportMap {
    /// 보고 서술자를 해석한다. 모양이 이상하면 `None`.
    pub fn parse(desc: &[u8]) -> Option<ReportMap> {
        let mut m = ReportMap::default();
        let (mut page, mut lmin, mut lmax, mut size, mut count, mut id) = (0u16, 0i32, 0i32, 0u32, 0u32, 0u8);
        let mut usages = [0u16; 64];
        let mut nu = 0usize;
        let (mut umin, mut umax) = (0u32, 0u32);
        let mut depth = 0u32;
        let mut top_seen = false;
        // 보고 번호별 현재 비트 위치(번호 8개까지)
        let mut ids = [0u8; 8];
        let mut offs = [0u32; 8];
        let mut nids = 0usize;
        let mut i = 0usize;
        while i < desc.len() {
            let b = desc[i];
            if b == 0xFE {
                // 긴 항목: 건너뜀
                let len = usize::from(*desc.get(i + 1)?);
                i += 3 + len;
                continue;
            }
            let len = match b & 3 {
                3 => 4,
                n => usize::from(n),
            };
            let data = desc.get(i + 1..i + 1 + len)?;
            let (ty, tag) = ((b >> 2) & 3, b >> 4);
            match (ty, tag) {
                (1, 0) => page = item_value(data, false) as u16,
                (1, 1) => lmin = item_value(data, true),
                (1, 2) => lmax = item_value(data, data.len() < 4 && lmin < 0),
                (1, 7) => size = item_value(data, false) as u32,
                (1, 8) => {
                    id = item_value(data, false) as u8;
                    m.uses_ids = true;
                }
                (1, 9) => count = item_value(data, false) as u32,
                (2, 0) => {
                    // Usage
                    if nu < usages.len() {
                        usages[nu] = item_value(data, false) as u16;
                        nu += 1;
                    }
                }
                (2, 1) => umin = item_value(data, false) as u32,
                (2, 2) => umax = item_value(data, false) as u32,
                (0, 10) => {
                    // Collection
                    if depth == 0 && !top_seen && nu > 0 {
                        top_seen = true;
                        m.kind = match (page, usages[0]) {
                            (1, 1) => Kind::Pointer,
                            (1, 2) => Kind::Mouse,
                            (1, 4) => Kind::Joystick,
                            (1, 5) => Kind::Gamepad,
                            (1, 6) | (1, 7) => Kind::Keyboard,
                            _ => Kind::Other,
                        };
                    }
                    depth += 1;
                    nu = 0;
                    umin = 0;
                    umax = 0;
                }
                (0, 12) => {
                    depth = depth.saturating_sub(1);
                    nu = 0;
                }
                (0, 8) => {
                    // Input
                    let flags = item_value(data, false) as u32;
                    let idx = match ids[..nids].iter().position(|&x| x == id) {
                        Some(k) => k,
                        None if nids < ids.len() => {
                            ids[nids] = id;
                            nids += 1;
                            nids - 1
                        }
                        None => return None,
                    };
                    let constant = flags & 1 != 0;
                    let variable = flags & 2 != 0;
                    let mut off = offs[idx];
                    if !constant && variable {
                        for k in 0..count.min(1024) {
                            let usage = if nu > 0 {
                                usages[(k as usize).min(nu - 1)]
                            } else if umax >= umin {
                                (umin + k.min(umax - umin)) as u16
                            } else {
                                0
                            };
                            if m.n < MAX_FIELDS && (1..=32).contains(&size) {
                                m.fields[m.n] = Field { id, page, usage, bit_off: off + k * size, bits: size as u8, lmin, lmax };
                                m.n += 1;
                            }
                        }
                    }
                    off = off.saturating_add(count.saturating_mul(size));
                    offs[idx] = off;
                    let bytes = (off as usize).div_ceil(8) + usize::from(m.uses_ids);
                    m.max_report_bytes = m.max_report_bytes.max(bytes);
                    nu = 0;
                    umin = 0;
                    umax = 0;
                }
                (0, 9) | (0, 11) => {
                    // Output / Feature: 사용 번호 목록만 비운다
                    nu = 0;
                    umin = 0;
                    umax = 0;
                }
                _ => {}
            }
            i += 1 + len;
        }
        (m.n > 0).then_some(m)
    }

    /// 보고 하나를 해석한다. 번호를 쓰는 장치인데 첫 바이트가 맞는 번호가 아니면 `None`.
    pub fn decode(&self, report: &[u8]) -> Option<PadState> {
        let (body, rid) = if self.uses_ids { (report.get(1..)?, report[0]) } else { (report, 0) };
        let mut st = PadState::default();
        let mut any = false;
        for f in &self.fields[..self.n] {
            if f.id != rid {
                continue;
            }
            let raw = bits(body, f.bit_off, f.bits)?;
            any = true;
            let v = if f.lmin < 0 { signed(raw, f.bits) } else { raw as i32 };
            match (f.page, f.usage) {
                (9, u @ 1..=32) => {
                    if v != 0 {
                        st.buttons |= 1 << (u - 1);
                    }
                }
                (1, 0x39) => {
                    // 모자: 값 lmin.. → 1..8, 범위 밖 = 중립
                    let k = v - f.lmin;
                    let span = f.lmax - f.lmin;
                    st.hat = if (0..=span).contains(&k) && span <= 8 { (k + 1).min(8) as u8 } else { 0 };
                }
                (1, u @ 0x30..=0x37) => {
                    let span = i64::from(f.lmax) - i64::from(f.lmin);
                    if span > 0 {
                        let scaled = (i64::from(v) - i64::from(f.lmin)) * 65535 / span - 32768;
                        st.axes[usize::from(u - 0x30)] = scaled.clamp(-32768, 32767) as i16;
                    }
                }
                _ => {}
            }
        }
        any.then_some(st)
    }
}

/// `data` 의 `off` 번째 비트부터 `n` 비트(LSB 먼저).
fn bits(data: &[u8], off: u32, n: u8) -> Option<u32> {
    let mut v = 0u32;
    for k in 0..u32::from(n) {
        let bit = off + k;
        let byte = *data.get((bit / 8) as usize)?;
        v |= u32::from((byte >> (bit % 8)) & 1) << k;
    }
    Some(v)
}

/// Xbox 360 유선 패드(클래스 FF / 하위 5D / 방식 01) 입력 보고(20바이트)를 [`PadState`] 로.
/// 단추 비트: 0 A, 1 B, 2 X, 3 Y, 4 LB, 5 RB, 6 Back, 7 Start, 8 L3, 9 R3, 10 Guide. 축: [LX, LY(위가 -), RX, RY, LT, RT].
pub fn xbox360(r: &[u8]) -> Option<PadState> {
    if r.len() < 14 || r[0] != 0x00 || r[1] != 0x14 {
        return None;
    }
    let (lo, hi) = (r[2], r[3]);
    let mut b = 0u32;
    let map_hi = [(4u8, 0u32), (5, 1), (6, 2), (7, 3), (0, 4), (1, 5)]; // (hi 비트, 결과 비트)
    for (src, dst) in map_hi {
        if hi & (1 << src) != 0 {
            b |= 1 << dst;
        }
    }
    for (src, dst) in [(5u8, 6u32), (4, 7), (6, 8), (7, 9)] {
        if lo & (1 << src) != 0 {
            b |= 1 << dst;
        }
    }
    if hi & 4 != 0 {
        b |= 1 << 10;
    }
    let (up, down, left, right) = (lo & 1 != 0, lo & 2 != 0, lo & 4 != 0, lo & 8 != 0);
    let hat = match (up, right, down, left) {
        (true, false, false, false) => 1,
        (true, true, false, false) => 2,
        (false, true, false, false) => 3,
        (false, true, true, false) => 4,
        (false, false, true, false) => 5,
        (false, false, true, true) => 6,
        (false, false, false, true) => 7,
        (true, false, false, true) => 8,
        _ => 0,
    };
    let s16 = |o: usize| i16::from_le_bytes([r[o], r[o + 1]]);
    let trig = |v: u8| (i32::from(v) * 257 - 32768).clamp(-32768, 32767) as i16;
    let mut axes = [0i16; 8];
    axes[0] = s16(6);
    axes[1] = s16(8).saturating_neg();
    axes[2] = s16(10);
    axes[3] = s16(12).saturating_neg();
    axes[4] = trig(r[4]);
    axes[5] = trig(r[5]);
    Some(PadState { buttons: b, axes, hat, joy: 0, idx: 0 })
}

/// 패드 상태 → MSX 조이스틱 한 개의 비트(1 = 눌림): 0 위 · 1 아래 · 2 왼쪽 · 3 오른쪽 · 4 단추 A · 5 단추 B.
/// 방향은 모자(십자 단추)와 왼쪽 스틱(축 0·1, 위가 −)을 합친다(스틱은 ±12000 밖). 반대 방향이 같이 눌리면 서로 지운다.
/// 단추: 1번(비트 0)·3번(비트 2) → A, 2번(비트 1)·4번(비트 3) → B (Xbox 360 에서는 A·X → A, B·Y → B).
pub fn to_msx_joy(s: &PadState) -> u8 {
    const DEAD: i16 = 12000;
    let (mut up, mut down, mut left, mut right) = (false, false, false, false);
    match s.hat {
        1 => up = true,
        2 => (up, right) = (true, true),
        3 => right = true,
        4 => (right, down) = (true, true),
        5 => down = true,
        6 => (down, left) = (true, true),
        7 => left = true,
        8 => (left, up) = (true, true),
        _ => {}
    }
    left |= s.axes[0] < -DEAD;
    right |= s.axes[0] > DEAD;
    up |= s.axes[1] < -DEAD;
    down |= s.axes[1] > DEAD;
    let mut j = 0u8;
    if up && !down {
        j |= 1;
    }
    if down && !up {
        j |= 2;
    }
    if left && !right {
        j |= 4;
    }
    if right && !left {
        j |= 8;
    }
    if s.buttons & 0b0101 != 0 {
        j |= 0x10;
    }
    if s.buttons & 0b1010 != 0 {
        j |= 0x20;
    }
    j
}


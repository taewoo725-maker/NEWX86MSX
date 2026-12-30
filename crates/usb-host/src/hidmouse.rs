// made in Kim.T.W. 수정일 : 2026-12-30
//! PC 마우스 보고 해석 — 9.0.23 `kernel/hidmouse.c` 와 같음 (입력 장치 이식).
//!
//! USB HID 보고 서술자에서 마우스(Generic Desktop / Mouse 또는 Pointer) 응용 모음을 찾아 단추·X·Y·휠의 비트 자리를 잡아 두고,
//! 보고가 올 때마다 이동량·단추로 바꾼다. 부트 프로토콜(`[단추, X, Y, 휠]` 바이트)은 고정 자리. PS/2 마우스 묶음(3·4 바이트)도 여기서 푼다.
//! 계산만 한다(하드웨어 접근 없음). 시험: 9.0.23 C 코드를 그대로 돌린 `testdata/input_expected.txt` 와 비교.

/// 보고 안 비트 위치·크기 (`size` 0 = 없음)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HidField {
    pub bit: u16,
    pub size: u16,
    pub sign: bool,
}

/// 해석한 마우스 보고 구조 (9.0.23 `HidMouse`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HidMouse {
    /// 0 = 보고 번호 없음
    pub report_id: u8,
    pub nbuttons: u8,
    pub btn_bit: u16,
    pub x: HidField,
    pub y: HidField,
    pub wheel: HidField,
    /// 부트 프로토콜(단추, X, Y, [휠] 바이트)
    pub boot: bool,
}

/// 보고 하나의 해석 결과: 이동량(오른쪽·아래 +)·휠(위로 +)·단추 비트(1 왼쪽 · 2 오른쪽 · 4 가운데)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MouseMove {
    pub dx: i32,
    pub dy: i32,
    pub dz: i32,
    pub buttons: u8,
}

fn uval(d: &[u8]) -> u32 {
    d.iter().take(4).enumerate().fold(0u32, |v, (i, &b)| v | (u32::from(b) << (8 * i)))
}

fn sval(d: &[u8]) -> i32 {
    let v = uval(d);
    match d.len() {
        1 => i32::from(v as u8 as i8),
        2 => i32::from(v as u16 as i16),
        _ => v as i32,
    }
}

#[derive(Clone, Copy, Default)]
struct Saved {
    page: u16,
    size: u16,
    count: u16,
    lmin: i32,
    rid: u8,
}

impl HidMouse {
    /// 부트 프로토콜 고정 형식 (9.0.23 `hidmouse_boot`)
    pub fn boot() -> Self {
        Self {
            boot: true,
            nbuttons: 3,
            btn_bit: 0,
            x: HidField { bit: 8, size: 8, sign: true },
            y: HidField { bit: 16, size: 8, sign: true },
            ..Self::default()
        }
    }

    /// 보고 서술자에서 마우스 응용 모음을 찾아 필드 자리를 잡는다 (9.0.23 `hidmouse_parse`). 마우스면 `Some`.
    pub fn parse(desc: &[u8]) -> Option<Self> {
        let mut m = Self::default();
        let (mut page, mut size, mut count, mut lmin, mut rid) = (0u16, 0u16, 0u16, 0i32, 0u8);
        let mut bitpos = [0u16; 256];
        let mut usage = [0u32; 16];
        let mut nu = 0usize;
        let (mut umin, mut umax) = (-1i32, -1i32);
        let (mut depth, mut mouse_depth) = (0i32, -1i32);
        let mut found = false;
        let mut stack = [Saved::default(); 4];
        let mut sp = 0usize;
        let len = desc.len();
        let mut i = 0usize;
        while i < len {
            let p = desc[i];
            if p == 0xFE {
                // 긴 항목: 건너뜀
                if i + 2 >= len {
                    break;
                }
                i += 3 + usize::from(desc[i + 1]);
                continue;
            }
            let mut n = usize::from(p & 3);
            if n == 3 {
                n = 4;
            }
            if i + 1 + n > len {
                break;
            }
            let d = &desc[i + 1..i + 1 + n];
            let ty = (p >> 2) & 3;
            let tag = p >> 4;
            i += 1 + n;
            if ty == 1 {
                // 전역
                match tag {
                    0 => page = uval(d) as u16,
                    1 => lmin = sval(d),
                    7 => size = uval(d) as u16,
                    8 => rid = uval(d) as u8,
                    9 => count = uval(d) as u16,
                    10 => {
                        if sp < 4 {
                            stack[sp] = Saved { page, size, count, lmin, rid };
                            sp += 1;
                        }
                    }
                    11 if sp > 0 => {
                        sp -= 1;
                        let s = stack[sp];
                        (page, size, count, lmin, rid) = (s.page, s.size, s.count, s.lmin, s.rid);
                    }
                    _ => {}
                }
                continue;
            }
            if ty == 2 {
                // 지역
                let mut u = uval(d);
                if n < 4 {
                    u |= u32::from(page) << 16;
                }
                if tag == 0 && nu < 16 {
                    usage[nu] = u;
                    nu += 1;
                } else if tag == 1 {
                    umin = (u & 0xFFFF) as i32;
                } else if tag == 2 {
                    umax = (u & 0xFFFF) as i32;
                }
                continue;
            }
            if ty != 0 {
                continue;
            }
            match tag {
                10 => {
                    // 모음 시작
                    let u = if nu > 0 { usage[0] } else { 0 };
                    if mouse_depth < 0 && uval(d) == 1 && (u == 0x0001_0002 || u == 0x0001_0001) {
                        mouse_depth = depth;
                    }
                    depth += 1;
                }
                12 => {
                    // 모음 끝
                    if depth > 0 {
                        depth -= 1;
                    }
                    if mouse_depth >= 0 && depth == mouse_depth {
                        if found {
                            return Some(m);
                        }
                        mouse_depth = -1;
                    }
                }
                8 => {
                    // 입력
                    let flags = uval(d);
                    if mouse_depth >= 0 && flags & 1 == 0 {
                        // 상수(채움)가 아닌 것
                        for k in 0..usize::from(count) {
                            let u = if k < nu {
                                usage[k]
                            } else if umin >= 0 {
                                (u32::from(page) << 16) | (if umin + k as i32 <= umax { umin + k as i32 } else { umax }) as u32
                            } else if nu > 0 {
                                usage[nu - 1]
                            } else {
                                0
                            };
                            let bit = (u32::from(bitpos[usize::from(rid)]) + k as u32 * u32::from(size)) as u16;
                            if (u >> 16) == 9 && m.nbuttons == 0 {
                                m.btn_bit = bit;
                                let rest = usize::from(count) - k;
                                m.nbuttons = if rest > 8 { 8 } else { rest as u8 };
                                m.report_id = rid;
                                break;
                            }
                            if (u >> 16) == 1 && flags & 4 != 0 {
                                // 상대값만 (태블릿 같은 절대값은 뺌)
                                let f = match u & 0xFFFF {
                                    0x30 => Some(&mut m.x),
                                    0x31 => Some(&mut m.y),
                                    0x38 => Some(&mut m.wheel),
                                    _ => None,
                                };
                                if let Some(f) = f
                                    && f.size == 0
                                {
                                    *f = HidField { bit, size, sign: lmin < 0 };
                                    m.report_id = rid;
                                }
                            }
                        }
                        if m.x.size != 0 && m.y.size != 0 {
                            found = true;
                        }
                    }
                    let b = &mut bitpos[usize::from(rid)];
                    *b = (u32::from(*b) + u32::from(size) * u32::from(count)) as u16;
                }
                _ => {}
            }
            nu = 0;
            umin = -1;
            umax = -1;
        }
        found.then_some(m)
    }

    fn field(r: &[u8], f: &HidField) -> i32 {
        if f.size == 0 || f.size > 32 {
            return 0;
        }
        let mut v = 0u32;
        for b in 0..u32::from(f.size) {
            let bit = usize::from(f.bit) + b as usize;
            let Some(&byte) = r.get(bit / 8) else { return 0 };
            v |= u32::from((byte >> (bit & 7)) & 1) << b;
        }
        if f.sign && f.size < 32 && (v >> (f.size - 1)) & 1 != 0 {
            v |= !0u32 << f.size;
        }
        v as i32
    }

    /// 보고 하나 해석 (9.0.23 `hidmouse_decode`). 이 마우스의 보고가 아니면 `None`.
    pub fn decode(&self, r: &[u8]) -> Option<MouseMove> {
        if self.boot {
            if r.len() < 3 {
                return None;
            }
            return Some(MouseMove {
                buttons: r[0] & 7,
                dx: i32::from(r[1] as i8),
                dy: i32::from(r[2] as i8),
                dz: if r.len() >= 4 { i32::from(r[3] as i8) } else { 0 },
            });
        }
        let mut r = r;
        if self.report_id != 0 {
            if r.is_empty() || r[0] != self.report_id {
                return None;
            }
            r = &r[1..];
        }
        let mut b = 0u8;
        for i in 0..usize::from(self.nbuttons) {
            let bit = usize::from(self.btn_bit) + i;
            if r.get(bit / 8).is_some_and(|&v| (v >> (bit & 7)) & 1 != 0) {
                b |= 1 << i;
            }
        }
        Some(MouseMove { buttons: b & 7, dx: Self::field(r, &self.x), dy: Self::field(r, &self.y), dz: Self::field(r, &self.wheel) })
    }
}

/// PS/2 마우스 묶음 모으기 (9.0.23 `Ps2Mouse`): 바이트를 하나씩 넣는다.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ps2Mouse {
    b: [u8; 4],
    n: usize,
    /// 다음 묶음 첫 바이트까지 버릴 바이트 수 ([`Ps2Mouse::lost`])
    skip: usize,
    /// 묶음 크기 3(기본) · 4(휠 있음)
    pub size: usize,
}

impl Default for Ps2Mouse {
    fn default() -> Self {
        Self { b: [0; 4], n: 0, skip: 0, size: 3 }
    }
}

impl Ps2Mouse {
    pub const fn new(size: usize) -> Self {
        Self { b: [0; 4], n: 0, skip: 0, size }
    }

    /// 묶음 모으기를 처음부터 (9.0.23 에서 `ps2m.n = 0`)
    pub fn reset(&mut self) {
        self.n = 0;
        self.skip = 0;
    }

    /// 여기서 바이트 `k` 개를 잃었다: 묶음 중간에 이어 붙이면 이동량이 단추로 읽히므로(안 누른 단추가 눌림) 다음 묶음의 첫 바이트까지 버린다
    pub fn lost(&mut self, k: u32) {
        let size = if self.size == 4 { 4 } else { 3 };
        // 이미 건너뛰던 중이면 그만큼 묶음 끝에서 앞이다
        let at = (size + self.n - self.skip + k as usize % size) % size;
        self.n = 0;
        self.skip = (size - at) % size;
    }

    /// 바이트 하나 (9.0.23 `ps2mouse_byte`). 묶음이 끝나면 이동량(오른쪽·아래 +)·휠·단추.
    pub fn byte(&mut self, v: u8) -> Option<MouseMove> {
        if self.skip > 0 {
            self.skip -= 1;
            return None;
        }
        if self.n == 0 && v & 0x08 == 0 {
            return None; // 첫 바이트는 비트 3 이 늘 1: 아니면 맞춰 버림
        }
        self.b[self.n] = v;
        self.n += 1;
        let size = if self.size == 4 { 4 } else { 3 };
        if self.n < size {
            return None;
        }
        self.n = 0;
        let s = self.b[0];
        if s & 0xC0 != 0 {
            return None; // 넘침: 버림
        }
        let x = i32::from(self.b[1]) - if s & 0x10 != 0 { 256 } else { 0 };
        let y = i32::from(self.b[2]) - if s & 0x20 != 0 { 256 } else { 0 };
        let dz = if size == 4 {
            let z = (self.b[3] & 0x0F) | if self.b[3] & 0x08 != 0 { 0xF0 } else { 0 };
            -i32::from(z as i8)
        } else {
            0
        };
        Some(MouseMove { dx: x, dy: -y, dz, buttons: s & 7 })
    }
}


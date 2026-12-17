// made in Kim.T.W. 수정일 : 2026-12-12
//! USB 게임패드 보고 → MSX 조이스틱 비트 — 9.0.23 `kernel/hidpad.c` 와 같음 (입력 장치 이식).
//!
//! HID 보고 서술자에서 X·Y 축, 방향 스위치(hat), 단추 1~16 의 자리를 찾아 두고, 보고가 올 때마다 [`PAD_UP`]… 비트로 바꾼다.
//! Xbox 360(XInput) 형식은 고정 자리. 9.0.23 과 같은 입력에서 같은 값이 나오게 한다(축 문턱·단추 배치 포함) —
//! 시험: 9.0.23 C 코드를 그대로 돌린 `testdata/input_expected.txt` 와 비교.
//!
//! 비트: 0 위 · 1 아래 · 2 왼쪽 · 3 오른쪽 · 4 단추 A · 5 단추 B (= MSX 조이스틱 포트 값) + 6 Start · 7 Select (포트에는 안 들어가고
//! Start = 메뉴 열기·닫기, Select = 일시 정지에 쓴다).
//! 4 바이트 개수 항목처럼 터무니없는 서술자에서 오래 돌지 않게, 한 입력 항목의 필드 수는 [`MAX_COUNT`] 로 자른다(9.0.23 은 자르지 않음 — 실제 장치는 훨씬 작음).

pub const PAD_UP: u8 = 0x01;
pub const PAD_DOWN: u8 = 0x02;
pub const PAD_LEFT: u8 = 0x04;
pub const PAD_RIGHT: u8 = 0x08;
pub const PAD_A: u8 = 0x10;
pub const PAD_B: u8 = 0x20;
/// 앞 단추 넷을 따로 (창의 패드 그림용 — MSX 에는 [`PAD_A`]·[`PAD_B`] 둘로만 감, 2026-12-12)
pub const FACE_A: u8 = 0x01;
pub const FACE_B: u8 = 0x02;
pub const FACE_X: u8 = 0x04;
pub const FACE_Y: u8 = 0x08;
pub const PAD_START: u8 = 0x40;
pub const PAD_SELECT: u8 = 0x80;

/// 한 입력 항목에서 따라가는 필드 수 상한
pub const MAX_COUNT: u32 = 1024;

/// 보고 안의 필드 한 개 (`size` 0 = 없음)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HidField {
    pub off: u16,
    pub size: u16,
    pub min: i32,
    pub max: i32,
    pub sign: bool,
}

/// 패드 종류
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PadType {
    /// 해석 못 함
    #[default]
    None,
    /// HID 게임패드·조이스틱
    Hid,
    /// Xbox 360 유선 패드
    Xbox360,
}

/// 해석한 패드 구조 (9.0.23 `HidPad`)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct HidPad {
    pub kind: PadType,
    /// 0 = 보고 번호 없음
    pub report_id: u8,
    pub x: HidField,
    pub y: HidField,
    pub hat: HidField,
    pub btn: [HidField; 16],
    pub nbtn: usize,
}

fn uval(d: &[u8]) -> u32 {
    d.iter().take(4).enumerate().fold(0u32, |v, (i, &b)| v | (u32::from(b) << (8 * i)))
}

fn sval(v: u32, n: usize) -> i32 {
    match n {
        1 => i32::from(v as u8 as i8),
        2 => i32::from(v as u16 as i16),
        _ => v as i32,
    }
}

fn bits(r: &[u8], off: u32, size: u32) -> u32 {
    let mut v = 0u32;
    for k in 0..size.min(32) {
        let bpos = off + k;
        let Some(&b) = r.get((bpos >> 3) as usize) else { break };
        if b & (1 << (bpos & 7)) != 0 {
            v |= 1 << k;
        }
    }
    v
}

fn fval(f: &HidField, r: &[u8]) -> i32 {
    let mut v = bits(r, u32::from(f.off), u32::from(f.size));
    if f.sign && f.size < 32 && v & (1u32 << (f.size - 1)) != 0 {
        v |= !0u32 << f.size;
    }
    v as i32
}

/// 축 → -1 / 0 / 1 (가운데에서 범위의 1/4 넘게 벗어나면)
fn axis(f: &HidField, r: &[u8]) -> i32 {
    if f.size == 0 {
        return 0;
    }
    let v = i64::from(fval(f, r));
    let (mut lo, mut hi) = (i64::from(f.min), i64::from(f.max));
    if hi <= lo {
        lo = 0;
        hi = (1i64 << f.size.min(31)) - 1;
    }
    let mid = lo + (hi - lo) / 2;
    let dz = (hi - lo) / 4;
    if v < mid - dz {
        -1
    } else if v > mid + dz {
        1
    } else {
        0
    }
}

impl HidPad {
    /// Xbox 360 유선 패드 (클래스 FF/5D/01)
    pub fn xinput() -> Self {
        Self { kind: PadType::Xbox360, ..Self::default() }
    }

    /// 보고 서술자 해석 (9.0.23 `hidpad_parse`). 게임패드(사용 페이지 1, 사용 4 조이스틱 / 5 게임패드)면 `Some`.
    pub fn parse(d: &[u8]) -> Option<Self> {
        let mut p = Self::default();
        let (mut page, mut rsize, mut rcount) = (0u32, 0u32, 0u32);
        let (mut lmin, mut lmax) = (0i32, 0i32);
        let mut usages = [0u32; 32];
        let mut nu = 0usize;
        let (mut umin, mut umax) = (0u32, 0u32);
        let mut has_range = false;
        let (mut is_pad, mut depth, mut pad_depth) = (false, 0i32, -1i32);
        let mut cur_id = 0u8;
        let mut bitpos = [0u32; 256];
        let mut got_id = -1i32;
        let len = d.len();
        let mut i = 0usize;
        while i < len {
            let b = d[i];
            i += 1;
            if b == 0xFE {
                // 긴 항목
                if i + 1 < len {
                    i += 2 + usize::from(d[i]);
                    continue;
                }
                break;
            }
            let mut n = usize::from(b & 3);
            if n == 3 {
                n = 4;
            }
            if i + n > len {
                break;
            }
            let v = uval(&d[i..i + n]);
            i += n;
            let ty = (b >> 2) & 3;
            let tag = b >> 4;
            if ty == 1 {
                // 전역
                match tag {
                    0 => page = v,
                    1 => lmin = sval(v, n),
                    2 => {
                        lmax = if n == 0 {
                            0
                        } else if lmin < 0 {
                            sval(v, n)
                        } else {
                            v as i32
                        }
                    }
                    7 => rsize = v,
                    8 => cur_id = v as u8,
                    9 => rcount = v,
                    _ => {}
                }
            } else if ty == 2 {
                // 지역
                let u = if n <= 2 { (page << 16) | v } else { v };
                if tag == 0 && nu < 32 {
                    usages[nu] = u;
                    nu += 1;
                } else if tag == 1 {
                    umin = u;
                    has_range = true;
                } else if tag == 2 {
                    umax = u;
                    has_range = true;
                }
            } else if ty == 0 {
                // 주 항목
                if tag == 10 {
                    // Collection
                    if nu > 0 && (usages[0] == 0x10004 || usages[0] == 0x10005) && pad_depth < 0 {
                        is_pad = true;
                        pad_depth = depth;
                    }
                    depth += 1;
                } else if tag == 12 {
                    // End Collection
                    depth -= 1;
                    if depth == pad_depth {
                        pad_depth = -2; // 첫 게임패드 모음만
                    }
                } else if tag == 8 {
                    // Input
                    let in_pad = pad_depth >= 0 && (got_id < 0 || got_id == i32::from(cur_id));
                    for k in 0..rcount.min(MAX_COUNT) {
                        let mut u = if has_range {
                            umin.wrapping_add(k)
                        } else if nu > 0 {
                            usages[if (k as usize) < nu { k as usize } else { nu - 1 }]
                        } else {
                            0
                        };
                        if has_range && umax != 0 && u > umax {
                            u = umax;
                        }
                        if in_pad && v & 1 == 0 {
                            // 상수가 아닌 데이터
                            let bp = bitpos[usize::from(cur_id)];
                            let f = HidField { off: bp as u16, size: rsize as u16, min: lmin, max: lmax, sign: lmin < 0 };
                            let mut hit = true;
                            if u == 0x10030 && p.x.size == 0 {
                                p.x = f;
                            } else if u == 0x10031 && p.y.size == 0 {
                                p.y = f;
                            } else if u == 0x10039 && p.hat.size == 0 {
                                p.hat = f;
                            } else if (u >> 16) == 9 && (1..=16).contains(&(u & 0xFFFF)) {
                                let bi = (u & 0xFFFF) as usize - 1;
                                p.btn[bi] = f;
                                if bi + 1 > p.nbtn {
                                    p.nbtn = bi + 1;
                                }
                            } else {
                                hit = false;
                            }
                            if hit && got_id < 0 {
                                got_id = i32::from(cur_id);
                            }
                        }
                        let bp = &mut bitpos[usize::from(cur_id)];
                        *bp = bp.wrapping_add(rsize);
                    }
                }
                if matches!(tag, 8..=11) {
                    nu = 0;
                    has_range = false;
                    umin = 0;
                    umax = 0;
                }
            }
        }
        if !is_pad || (p.x.size == 0 && p.hat.size == 0) {
            return None;
        }
        p.report_id = if got_id > 0 { got_id as u8 } else { 0 };
        p.kind = PadType::Hid;
        Some(p)
    }

    /// 보고 하나 → 앞 단추 넷 `FACE_*` (이 패드의 보고가 아니면 0). [`decode`](Self::decode) 와 같은 배치:
    /// XInput 은 A·B·X·Y 그대로, HID 는 1 → A, 2 → B, 3 → X, 4 → Y (1·3 이 MSX A, 2·4 가 MSX B)
    pub fn face(&self, r: &[u8]) -> u8 {
        let mut f = 0u8;
        if self.kind == PadType::Xbox360 {
            if r.len() < 10 || r[0] != 0x00 {
                return 0;
            }
            let b = u16::from(r[3]) << 8;
            for (m, v) in [(0x1000, FACE_A), (0x2000, FACE_B), (0x4000, FACE_X), (0x8000, FACE_Y)] {
                if b & m != 0 {
                    f |= v;
                }
            }
            return f;
        }
        if self.kind != PadType::Hid {
            return 0;
        }
        let mut r = r;
        if self.report_id != 0 {
            if r.is_empty() || r[0] != self.report_id {
                return 0;
            }
            r = &r[1..];
        }
        for (i, b) in self.btn.iter().enumerate().take(self.nbtn.min(4)) {
            if b.size != 0 && bits(r, u32::from(b.off), 1) != 0 {
                f |= [FACE_A, FACE_B, FACE_X, FACE_Y][i];
            }
        }
        f
    }

    /// 보고 하나 → `PAD_*` 비트. 이 패드의 보고가 아니면 `None` (9.0.23 `hidpad_decode`)
    pub fn decode(&self, r: &[u8]) -> Option<u8> {
        let mut j = 0u8;
        if self.kind == PadType::Xbox360 {
            // 0 종류, 1 길이, 2~3 단추, 6~9 왼쪽 스틱
            if r.len() < 10 || r[0] != 0x00 {
                return None;
            }
            let b = u16::from(r[2]) | (u16::from(r[3]) << 8);
            if b & 0x0001 != 0 {
                j |= PAD_UP;
            }
            if b & 0x0002 != 0 {
                j |= PAD_DOWN;
            }
            if b & 0x0004 != 0 {
                j |= PAD_LEFT;
            }
            if b & 0x0008 != 0 {
                j |= PAD_RIGHT;
            }
            if b & 0x0010 != 0 {
                j |= PAD_START;
            }
            if b & 0x0020 != 0 {
                j |= PAD_SELECT;
            }
            if b & 0x5000 != 0 {
                j |= PAD_A; // A, X
            }
            if b & 0xA000 != 0 {
                j |= PAD_B; // B, Y
            }
            let lx = i16::from_le_bytes([r[6], r[7]]);
            let ly = i16::from_le_bytes([r[8], r[9]]);
            if lx < -12000 {
                j |= PAD_LEFT;
            }
            if lx > 12000 {
                j |= PAD_RIGHT;
            }
            if ly > 12000 {
                j |= PAD_UP; // XInput 은 위가 +값
            }
            if ly < -12000 {
                j |= PAD_DOWN;
            }
            return Some(j);
        }
        if self.kind != PadType::Hid {
            return None;
        }
        let mut r = r;
        if self.report_id != 0 {
            if r.is_empty() || r[0] != self.report_id {
                return None;
            }
            r = &r[1..];
        }
        let x = axis(&self.x, r);
        let y = axis(&self.y, r);
        if x < 0 {
            j |= PAD_LEFT;
        }
        if x > 0 {
            j |= PAD_RIGHT;
        }
        if y < 0 {
            j |= PAD_UP;
        }
        if y > 0 {
            j |= PAD_DOWN;
        }
        if self.hat.size != 0 {
            // 0 위, 시계 방향 8방향, 범위 밖 = 가운데
            let h = i64::from(fval(&self.hat, r)) - i64::from(self.hat.min);
            let n = i64::from(self.hat.max) - i64::from(self.hat.min) + 1;
            if n == 8 && (0..8).contains(&h) {
                const DIR8: [u8; 8] = [
                    PAD_UP,
                    PAD_UP | PAD_RIGHT,
                    PAD_RIGHT,
                    PAD_RIGHT | PAD_DOWN,
                    PAD_DOWN,
                    PAD_DOWN | PAD_LEFT,
                    PAD_LEFT,
                    PAD_LEFT | PAD_UP,
                ];
                j |= DIR8[h as usize];
            } else if n == 4 && (0..4).contains(&h) {
                const DIR4: [u8; 4] = [PAD_UP, PAD_RIGHT, PAD_DOWN, PAD_LEFT];
                j |= DIR4[h as usize];
            }
        }
        // 단추: 1·3 → A, 2·4 → B (어느 쪽 배치든 앞 단추 넷이 모두 쓰이게), 9 Select, 10 Start
        for (i, f) in self.btn.iter().enumerate().take(self.nbtn.min(16)) {
            if f.size == 0 || bits(r, u32::from(f.off), 1) == 0 {
                continue;
            }
            match i {
                0 | 2 => j |= PAD_A,
                1 | 3 => j |= PAD_B,
                8 => j |= PAD_SELECT,
                9 => j |= PAD_START,
                _ => {}
            }
        }
        Some(j)
    }
}


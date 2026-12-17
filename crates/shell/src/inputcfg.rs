// made in Kim.T.W. 수정일 : 2026-11-28
//! 입력 장치 설정 키 — 9.0.23 `fe.c` 설정 표(`FeOpt`)·`ini_parse_lines` 와 같은 이름·같은 범위 검사.
//!
//! | 키 | 뜻 | 범위(틀리면) |
//! |---|---|---|
//! | `Joy1`·`Joy2` | 조이스틱 포트 연결: 0 없음 · 1 키보드 · 2 패드 첫째 · 3 패드 둘째 | 0~3 (틀리면 0) |
//! | `Joy1Keys`·`Joy2Keys` | 키보드 조이스틱 키 6 개(위·아래·왼쪽·오른쪽·A·B) 스캔 코드 16진 12 글자 | 12 글자 16진 (아니면 무시) |
//! | `MouseSens` | 감도 % | 25~400 (틀리면 100) |
//! | `MouseUse` | 마우스 사용 | 0/1 |
//! | `MouseInvX`·`MouseInvY`·`MouseLock` | 좌우·상하 뒤집기, 수동 잠금 | 0/1 |
//! | `MouseWheel` | 휠 한 칸 줄 수 | 1~5 (틀리면 1) |
//! | `MouseOff` | 장치별 사용 안 함 비트(n 번째 = 비트 n) | `& 0xFF` |
//! | `TouchpadUse` | 터치패드(PS/2·펌웨어·I2C) 사용 (없으면 처음: 다른 마우스가 있으면 끔) | 0/1 |
//! | `MouseDriver` | USB 마우스 읽기: 0 펌웨어 드라이버 먼저 · 1 직접 · 2 직접(동기) | 0~2 (틀리면 0) |
//!
//! `MousePort` 는 이미 `settings.rs` 가 읽는다. 값이 없으면 `None`(= 기본값을 씀).

use crate::joyin;

/// 입력 장치 설정. 파일에 없으면 `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct InputCfg {
    pub joy: [Option<u8>; 2],
    pub joy_keys: [Option<[u8; 6]>; 2],
    pub mouse_sens: Option<u16>,
    pub mouse_use: Option<bool>,
    pub mouse_inv_x: Option<bool>,
    pub mouse_inv_y: Option<bool>,
    pub mouse_lock: Option<bool>,
    pub mouse_wheel: Option<u8>,
    pub mouse_off: Option<u8>,
    pub touchpad: Option<bool>,
    pub mouse_driver: Option<u8>,
}

/// 9.0.23 `ini_long`: 숫자가 없으면 0 (앞의 공백·부호 허용, 뒤의 글자는 무시)
fn long(v: &str) -> i64 {
    let t = v.trim_start();
    let (neg, d) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let n = d.bytes().take_while(u8::is_ascii_digit).count();
    let x = d[..n.min(18)].parse::<i64>().unwrap_or(0);
    if neg { -x } else { x }
}

impl InputCfg {
    pub const fn new() -> Self {
        Self {
            joy: [None; 2],
            joy_keys: [None; 2],
            mouse_sens: None,
            mouse_use: None,
            mouse_inv_x: None,
            mouse_inv_y: None,
            mouse_lock: None,
            mouse_wheel: None,
            mouse_off: None,
            touchpad: None,
            mouse_driver: None,
        }
    }

    /// 키 하나를 읽는다. 이 모음의 키였으면 `true`.
    pub fn parse_key(&mut self, k: &str, v: &str) -> bool {
        match k {
            "Joy1" | "Joy2" => {
                let x = long(v);
                self.joy[usize::from(k == "Joy2")] =
                    Some(if (0..=3).contains(&x) { x as u8 } else { 0 });
            }
            "Joy1Keys" | "Joy2Keys" => {
                // 9.0.23 `joy_load`: 12 글자 16진이 아니면 그대로 둠
                if let Some(keys) = joyin::parse_keys(v) {
                    self.joy_keys[usize::from(k == "Joy2Keys")] = Some(keys);
                }
            }
            "MouseSens" => {
                let x = long(v);
                self.mouse_sens = Some(if (25..=400).contains(&x) {
                    x as u16
                } else {
                    100
                });
            }
            "MouseUse" => self.mouse_use = Some(long(v) != 0),
            "MouseInvX" => self.mouse_inv_x = Some(long(v) != 0),
            "MouseInvY" => self.mouse_inv_y = Some(long(v) != 0),
            "MouseLock" => self.mouse_lock = Some(long(v) != 0),
            "MouseWheel" => {
                let x = long(v);
                self.mouse_wheel = Some(if (1..=5).contains(&x) { x as u8 } else { 1 });
            }
            "MouseOff" => self.mouse_off = Some((long(v) & 0xFF) as u8),
            "TouchpadUse" => self.touchpad = Some(long(v) != 0),
            "MouseDriver" => {
                let x = long(v);
                self.mouse_driver = Some(if (0..=2).contains(&x) { x as u8 } else { 0 });
            }
            _ => return false,
        }
        true
    }

    /// 쓸 줄 모두를 `f(키, 값)` 으로 넘긴다 (값이 `Some` 인 것만). `f` 가 `None` 을 돌려주면(자리 모자람) 거기서 멈추고 `None`.
    pub fn lines(&self, mut f: impl FnMut(&str, &str) -> Option<()>) -> Option<()> {
        fn num(n: u32, b: &mut [u8; 10]) -> &str {
            let mut i = b.len();
            let mut v = n;
            loop {
                i -= 1;
                b[i] = b'0' + (v % 10) as u8;
                v /= 10;
                if v == 0 {
                    break;
                }
            }
            core::str::from_utf8(&b[i..]).unwrap_or("0")
        }
        let mut nb = [0u8; 10];
        for (p, m) in self.joy.iter().enumerate() {
            if let Some(m) = *m {
                f(
                    if p == 0 { "Joy1" } else { "Joy2" },
                    num(u32::from(m), &mut nb),
                )?;
            }
        }
        for (p, k) in self.joy_keys.iter().enumerate() {
            if let Some(k) = *k {
                let mut j = joyin::Joy::new();
                j.keys[p] = k;
                let t = j.keys_text(p);
                f(
                    if p == 0 { "Joy1Keys" } else { "Joy2Keys" },
                    core::str::from_utf8(&t).ok()?,
                )?;
            }
        }
        if let Some(v) = self.mouse_sens {
            f("MouseSens", num(u32::from(v), &mut nb))?;
        }
        for (key, v) in [
            ("MouseUse", self.mouse_use),
            ("MouseInvX", self.mouse_inv_x),
            ("MouseInvY", self.mouse_inv_y),
            ("MouseLock", self.mouse_lock),
        ] {
            if let Some(b) = v {
                f(key, if b { "1" } else { "0" })?;
            }
        }
        if let Some(v) = self.mouse_wheel {
            f("MouseWheel", num(u32::from(v), &mut nb))?;
        }
        if let Some(v) = self.mouse_off {
            f("MouseOff", num(u32::from(v), &mut nb))?;
        }
        if let Some(b) = self.touchpad {
            f("TouchpadUse", if b { "1" } else { "0" })?;
        }
        if let Some(v) = self.mouse_driver {
            f("MouseDriver", num(u32::from(v), &mut nb))?;
        }
        Some(())
    }
}


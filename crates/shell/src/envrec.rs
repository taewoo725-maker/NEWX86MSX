// made in Kim.T.W. 수정일 : 2026-12-20
//! 기종별 설정 (대조 점검 3번 — 9.0.23 `fe.c` "기종별 실행 환경": `Env`·`env_find`·`env_save_current`·`env_apply`·`env_parse`·`envv_parse`·`cmos_parse`·`cmos_capture`).
//!
//! 기종마다 슬롯 확장·MSX 마우스 포트·마우스 반전·수동 잠금·특수 카트리지(슬롯 8 칸)·하드 디스크 이미지 둘·가상 하드(폴더 6 칸 + 용량·형식)·
//! 배터리 백업(RTC 블록 1~3 + S1985 RAM)을 기억한다. 최대 8 기종 — 가득 차면 가장 오래된 것을 밀어낸다.
//! 기록 묶음은 셋: 0 = 기종 상태 저장 1(`Env<n>`·`EnvV<n>`·`Cmos<n>`), 1 = 상태 저장 2(`Rs2Env<n>`·`Rs2EnvV<n>`·`Rs2Cmos<n>`),
//! 2 = 둘 다 끈 세션의 메모리뿐인 기록(파일에 안 씀). 어느 묶음을 쓰는지는 부팅 때 정해진 저장 모드(`mode`)가 정한다.
//!
//! 이 파일은 순수한 자료·규칙만 가진다(펌웨어·기계를 모름). 부팅·저장 때 `main.rs` 가 [`EnvStore::save_current`]·[`EnvStore::plan`] 을 부른다.
//! `tools/env_ref` 가 9.0.23 코드를 그대로 잘라 만든 기대값(`testdata/env_ref_expected.txt`)과 같은 스크립트로 글자 그대로 비교한다(시험 `matches_9023`).
//!
//! 마우스 포트는 9.0.23 값으로 다룬다: `mouse_port` 0 없음 · 1 포트 1 · 2 포트 2, 기록의 `mport` = `mouse_port + 1`(0 = 정하지 않음).

use msx_core::spcat::kind_from_setting;

/// 기록 키인가 (`Env1`~`8`·`EnvV<n>`·`Cmos<n>`·`Rs2…`)
pub fn is_record_key(k: &str) -> bool {
    let digit = |base: &str| {
        k.len() == base.len() + 1
            && k.starts_with(base)
            && matches!(k.as_bytes()[base.len()], b'1'..=b'8')
    };
    ["Env", "EnvV", "Cmos", "Rs2Env", "Rs2EnvV", "Rs2Cmos"]
        .iter()
        .any(|b| digit(b))
}

/// 기록 묶음 수 (상태 저장 1·2·메모리뿐)
pub const SETS: usize = 3;
/// 묶음마다 기종 수 (9.0.23 `Env envs_all[3][8]`)
pub const ENV_N: usize = 8;
/// 카트리지 슬롯 수 (9.0.23 `MSX_CART_SLOTS`)
pub const SLOTS: usize = msx_core::msx::CART_SLOTS;
/// 가상 하드 칸 수 (`VHD_N`)
pub const VHD_N: usize = 6;
/// 가상 하드 폴더 이름 칸 (`VHD_NAME`, 끝 0 포함)
pub const VHD_NAME: usize = 96;
/// 하드 이미지 경로 칸 (끝 0 포함) — 9.0.23 은 `FE_PATH_MAX` 1024, 이 판의 경로 칸(`usbmenu::Extra::path_h`)은 128 이라 넉넉히 256
pub const HD_PATH: usize = 256;
/// 기종 이름 칸 (`char machine[64]`, 끝 0 포함 — 63 바이트까지)
pub const MACHINE_N: usize = 64;

/// 끝 0 으로 끝나는 고정 칸 글 (9.0.23 `char[N]` 과 같은 규칙: 넘치면 자르되 UTF-8 글자 가운데서는 끊지 않음)
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CStr<const N: usize>([u8; N]);

impl<const N: usize> CStr<N> {
    pub const fn new() -> Self {
        Self([0; N])
    }
    /// 글자 수(바이트) — 첫 0 까지
    pub fn len(&self) -> usize {
        self.0.iter().position(|&b| b == 0).unwrap_or(N)
    }
    pub fn is_empty(&self) -> bool {
        self.0[0] == 0
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0[..self.len()]
    }
    /// UTF-8 로 읽히는 앞부분 (끊긴 글자는 버림 — 파일에서 읽을 때 바이트로 자른 경우)
    pub fn as_str(&self) -> &str {
        let b = self.bytes();
        match core::str::from_utf8(b) {
            Ok(s) => s,
            Err(e) => core::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or(""),
        }
    }
    pub fn clear(&mut self) {
        self.0 = [0; N];
    }
    /// 9.0.23 `copy_str`: 앞 `N-1` 바이트를 복사하고 글자 가운데면 그 글자를 뺌
    pub fn set(&mut self, s: &[u8]) {
        let n = N - 1;
        let mut i = s.len().min(n);
        self.0[..i].copy_from_slice(&s[..i]);
        if s.len() > i && s[i] & 0xC0 == 0x80 {
            while i > 0 && self.0[i - 1] & 0xC0 == 0x80 {
                i -= 1;
            }
            i = i.saturating_sub(1);
        }
        self.0[i..].fill(0);
    }
    /// 9.0.23 `env_parse` 처럼 한 바이트씩 덧붙임 (`k` 가 `limit` 보다 작을 때만, 끝 0 을 둠)
    fn push(&mut self, k: &mut usize, limit: usize, c: u8) {
        if *k < limit {
            self.0[*k] = c;
            *k += 1;
            self.0[*k] = 0;
        }
    }
}

impl<const N: usize> Default for CStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> core::fmt::Debug for CStr<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// 기종 하나의 기록 (9.0.23 `Env`)
#[derive(Clone, Copy)]
pub struct Env {
    pub machine: CStr<MACHINE_N>,
    pub expand: i32,
    /// 슬롯마다 특수 카트리지 설정 값 (`sp_code`: 64·65·100 + 종류, 0 = 없음)
    pub special: [i32; SLOTS],
    pub has_cmos: bool,
    pub rtc: [[u8; 13]; 3],
    pub s1985: [u8; 16],
    pub hd: CStr<HD_PATH>,
    pub hd2: CStr<HD_PATH>,
    /// 마우스 포트 + 1 (0 = 정하지 않음, 파일에는 `expand + 10 × mport + 100 × mflags`)
    pub mport: i32,
    /// 마우스 X 반전(1)·Y 반전(2)·수동 잠금(4), 8 = 저장됨
    pub mflags: i32,
    pub has_v: bool,
    pub vhd: [CStr<VHD_NAME>; VHD_N],
    pub vmb: [i32; VHD_N],
    pub vkind: [i32; VHD_N],
}

impl Env {
    pub const fn new() -> Self {
        Self {
            machine: CStr::new(),
            expand: 0,
            special: [0; SLOTS],
            has_cmos: false,
            rtc: [[0; 13]; 3],
            s1985: [0; 16],
            hd: CStr::new(),
            hd2: CStr::new(),
            mport: 0,
            mflags: 0,
            has_v: false,
            vhd: [CStr::new(); VHD_N],
            vmb: [0; VHD_N],
            vkind: [0; VHD_N],
        }
    }
}

impl Default for Env {
    fn default() -> Self {
        Self::new()
    }
}

/// 저장할 때 "지금 값" (9.0.23 의 전역 `slot_expand`·`mouse_port`·`cart_special` … 를 모은 것)
#[derive(Clone, Copy, Debug)]
pub struct Snap<'a> {
    pub slot_expand: i32,
    /// 9.0.23 `mouse_port` (0 없음 · 1 포트 1 · 2 포트 2)
    pub mouse_port: i32,
    pub invx: bool,
    pub invy: bool,
    pub lock: bool,
    pub special: [i32; SLOTS],
    /// 지금 꽂힌 하드 이미지 경로 (없으면 "")
    pub hd: &'a str,
    pub hd2: &'a str,
    /// 가상 하드 (폴더, 용량 MB, 형식) — 폴더가 비면 연결 안 함
    pub vhd: [(&'a str, i32, i32); VHD_N],
    /// 프로그램이 찾아서 자동으로 꽂은 X86 Multimedia 슬롯 (없으면 −1, 9.0.23 `mm_auto_slot`) — 기종 기록에는 적지 않음
    pub mm_auto: i32,
    /// 슬롯마다 카트리지가 꽂혀 있나
    pub present: [bool; SLOTS],
}

/// 기종 환경을 적용하는 법 (9.0.23 `env_apply` 가 하는 일을 값으로)
#[derive(Clone, Copy, Debug)]
pub enum VhdPlan<'a> {
    /// 그대로 (처음 켤 때·같은 기종 다시 켜기)
    Keep,
    /// 기록의 가상 하드로 바꿈
    Set(&'a Env),
    /// 다른 기종으로 바꿨는데 기록이 없어 비움
    Clear,
}

#[derive(Clone, Copy, Debug)]
pub struct Plan<'a> {
    /// 배터리 백업 되살리기 (기록에 있으면)
    pub cmos: Option<&'a Env>,
    /// 슬롯 확장 (9.0.23 `slot_expand`)
    pub expand: i32,
    /// 마우스 포트(9.0.23 값)를 이 값으로
    pub mouse_port: Option<i32>,
    /// 마우스 (X 반전, Y 반전, 수동 잠금)
    pub mouse_flags: Option<(bool, bool, bool)>,
    pub vhd: VhdPlan<'a>,
    /// 슬롯마다 꽂을 특수 카트리지 종류 (`special_kind`, −1 = 안 꽂음) — 먼저 모든 슬롯을 비운 뒤
    pub special: [i32; SLOTS],
    /// 꽂을 하드 이미지 (마스터, 슬레이브) — 먼저 지금 하드를 뺀 뒤. 빈 글 = 안 꽂음 (슬레이브는 마스터가 꽂힌 때만)
    pub hd: [&'a str; 2],
}

impl core::fmt::Debug for Env {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Env({:?})", self.machine)
    }
}

/// 기록 보관소 — 세 묶음 × 최대 8 기종
pub struct EnvStore {
    sets: [[Env; ENV_N]; SETS],
    n: [u8; SETS],
    /// 부팅 때 정해진 저장 모드 (0 = 둘 다 끔, 1 = 상태 저장 1, 2 = 상태 저장 2 — 9.0.23 `resume_boot`)
    mode: u8,
    /// 지금의 스위치 (9.0.23 `resume_on`·`resume2_on` — 실행 중 끄면 그 순간부터 저장·복원을 멈춤)
    sw: [bool; 2],
}

impl EnvStore {
    pub const fn new() -> Self {
        Self {
            sets: [[Env::new(); ENV_N]; SETS],
            n: [0; SETS],
            mode: 1,
            sw: [true, false],
        }
    }

    /// 기록을 모두 지운다 (저장 모드는 그대로)
    pub fn clear(&mut self) {
        self.sets = [[Env::new(); ENV_N]; SETS];
        self.n = [0; SETS];
    }

    /// 저장 모드와 스위치를 정한다 (9.0.23 `resume_boot = resume_on ? 1 : resume2_on ? 2 : 0` — 부팅 때 한 번, 스위치는 나중에 바꿔도 됨)
    pub fn set_resume(&mut self, mode: u8, on1: bool, on2: bool) {
        self.mode = mode.min(2);
        self.sw = [on1, on2];
    }

    /// 지금 쓰는 묶음 (9.0.23 `env_set_index`)
    pub fn set_index(&self) -> usize {
        match self.mode {
            1 => 0,
            2 => 1,
            _ => 2,
        }
    }

    /// 기종 상태 저장이 켜져 있나 (9.0.23 `resume_any`: 설정에서 끄면 그 순간부터 저장·복원을 멈춤)
    pub fn any(&self) -> bool {
        match self.mode {
            1 => self.sw[0],
            2 => self.sw[1],
            _ => false,
        }
    }

    pub fn mode(&self) -> u8 {
        self.mode
    }

    /// 묶음 `s` 의 기록 수
    pub fn count(&self, s: usize) -> usize {
        usize::from(self.n[s])
    }

    /// 묶음 `s` 의 `i` 번째 기록
    pub fn get(&self, s: usize, i: usize) -> Option<&Env> {
        (i < self.count(s)).then(|| &self.sets[s][i])
    }

    /// 9.0.23 `env_find`: 기종 이름으로 찾는다. `create` 면 없을 때 만들고(가득 차면 가장 오래된 것을 밀어냄) 인덱스를 돌려준다
    pub fn find(&mut self, set: usize, name: &str, create: bool) -> Option<usize> {
        let n = self.count(set);
        if let Some(i) = (0..n).find(|&i| self.sets[set][i].machine.bytes() == name.as_bytes()) {
            return Some(i);
        }
        if !create {
            return None;
        }
        if n < ENV_N {
            let mut e = Env::new();
            e.machine.set(name.as_bytes());
            self.sets[set][n] = e;
            self.n[set] += 1;
            return Some(n);
        }
        self.sets[set].copy_within(1..ENV_N, 0); // 가장 오래된 것을 밀어냄
        let mut e = Env::new();
        e.machine.set(name.as_bytes());
        self.sets[set][ENV_N - 1] = e;
        Some(ENV_N - 1)
    }

    fn find_ro(&self, set: usize, name: &str) -> Option<&Env> {
        self.sets[set][..self.count(set)]
            .iter()
            .find(|e| e.machine.bytes() == name.as_bytes())
    }

    // ---- 읽기

    /// 설정 파일 글에서 기록 줄(`Env<n>`·`EnvV<n>`·`Cmos<n>`·`Rs2…`)을 읽는다 (그 밖의 줄은 무시)
    pub fn parse_text(&mut self, text: &[u8]) {
        let t = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
        for raw in t.split(|&b| b == b'\n') {
            let raw = raw.strip_suffix(b"\r").unwrap_or(raw);
            let Ok(line) = core::str::from_utf8(raw) else {
                continue;
            };
            if line.starts_with(';') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                self.parse_line(k.trim(), v);
            }
        }
    }

    /// 키 하나. 기록 키(`Env1`~`Env8` 등)면 읽고 `true`
    pub fn parse_line(&mut self, k: &str, v: &str) -> bool {
        let digit = |base: &str| {
            k.len() == base.len() + 1
                && k.starts_with(base)
                && matches!(k.as_bytes()[base.len()], b'1'..=b'8')
        };
        if digit("Env") {
            self.env_parse(0, v.as_bytes());
        } else if digit("EnvV") {
            self.envv_parse(0, v.as_bytes());
        } else if digit("Cmos") {
            self.cmos_parse(0, v.as_bytes());
        } else if digit("Rs2Env") {
            self.env_parse(1, v.as_bytes());
        } else if digit("Rs2EnvV") {
            self.envv_parse(1, v.as_bytes());
        } else if digit("Rs2Cmos") {
            self.cmos_parse(1, v.as_bytes());
        } else {
            return false;
        }
        true
    }

    /// 9.0.23 `env_parse`: `기종|expand+10×mport+100×mflags|특수1|…|특수4|하드|슬레이브|특수5|…|특수8`
    fn env_parse(&mut self, set: usize, v: &[u8]) {
        if self.count(set) >= ENV_N {
            return;
        }
        let idx = self.count(set);
        let mut e = Env::new();
        let (mut f, mut k) = (0usize, 0usize);
        let dig = |c: u8| i32::from(c as i8) - i32::from(b'0');
        let mut p = 0usize;
        loop {
            let c = v.get(p).copied().unwrap_or(0);
            if c == b'|' || c == 0 {
                f += 1;
                k = 0;
                if c == 0 {
                    break;
                }
                p += 1;
                continue;
            }
            if f == 0 {
                e.machine.push(&mut k, MACHINE_N - 1, c);
            } else if f == 1 {
                e.expand = e.expand.wrapping_mul(10).wrapping_add(dig(c));
            } else if f - 2 < 4 {
                e.special[f - 2] = e.special[f - 2].wrapping_mul(10).wrapping_add(dig(c));
            } else if f == 6 && k < HD_PATH - 1 {
                e.hd.push(&mut k, HD_PATH - 1, c);
            } else if f == 7 && k < HD_PATH - 1 {
                e.hd2.push(&mut k, HD_PATH - 1, c);
            } else if f >= 8 && f - 4 < SLOTS {
                e.special[f - 4] = e.special[f - 4].wrapping_mul(10).wrapping_add(dig(c));
            }
            p += 1;
        }
        e.mport = e.expand / 10 % 10;
        e.mflags = e.expand / 100 % 16;
        e.expand %= 10;
        if !e.machine.is_empty() {
            self.sets[set][idx] = e;
            self.n[set] += 1;
        }
    }

    /// `기종|C,D,E,F,G,H|MB:종류,…` 의 앞 기종 이름 (64 바이트 미만, `|` 가 있어야 함) 과 나머지
    fn split_name(v: &[u8]) -> Option<(&[u8], &[u8])> {
        let bar = v.iter().position(|&b| b == b'|')?;
        let nul = v.iter().position(|&b| b == 0).unwrap_or(v.len());
        if bar >= nul || bar >= 64 {
            return None;
        }
        Some((&v[..bar], &v[bar + 1..nul]))
    }

    /// 9.0.23 `envv_parse`
    fn envv_parse(&mut self, set: usize, v: &[u8]) {
        let Some((name, mut p)) = Self::split_name(v) else {
            return;
        };
        let Ok(name) = core::str::from_utf8(name) else {
            return;
        };
        let Some(i) = self.find(set, name, true) else {
            return;
        };
        let e = &mut self.sets[set][i];
        for dir in &mut e.vhd {
            let mut n = 0usize;
            dir.clear();
            while let Some(&c) = p.first().filter(|&&c| c != b',' && c != b'|') {
                dir.push(&mut n, VHD_NAME - 1, c);
                p = &p[1..];
            }
            if dir.bytes() == b"-" {
                dir.clear();
            }
            if p.first() == Some(&b',') {
                p = &p[1..];
            }
        }
        if p.first() == Some(&b'|') {
            p = &p[1..];
        }
        let mut slot = 0usize;
        while slot < VHD_N && !p.is_empty() {
            let mb = ini_long(p);
            while let Some(&c) = p.first() {
                if c == b':' || c == b',' {
                    break;
                }
                p = &p[1..];
            }
            let mut kd = 0i64;
            if p.first() == Some(&b':') {
                p = &p[1..];
                kd = ini_long(p);
            }
            while let Some(&c) = p.first() {
                if c == b',' {
                    break;
                }
                p = &p[1..];
            }
            if p.first() == Some(&b',') {
                p = &p[1..];
            }
            e.vmb[slot] = if (1..=4095).contains(&mb) {
                mb as i32
            } else {
                32
            };
            e.vkind[slot] = if (0..=3).contains(&kd) { kd as i32 } else { 0 };
            slot += 1;
        }
        e.has_v = e.vhd.iter().any(|d| !d.is_empty());
    }

    /// 9.0.23 `cmos_parse`: `기종|RTC 39자(16진 한 자리씩)|S1985 32자`
    fn cmos_parse(&mut self, set: usize, v: &[u8]) {
        let Some((name, mut p)) = Self::split_name(v) else {
            return;
        };
        let Ok(name) = core::str::from_utf8(name) else {
            return;
        };
        let Some(i) = self.find(set, name, true) else {
            return;
        };
        let e = &mut self.sets[set][i];
        let mut i = 0usize;
        while i < 39 && p.first().is_some_and(|&c| c != b'|') {
            e.rtc[i / 13][i % 13] = hex_val(p[0]);
            p = &p[1..];
            i += 1;
        }
        if p.first() == Some(&b'|') {
            p = &p[1..];
        }
        let mut i = 0usize;
        while i < 16 && p.len() >= 2 {
            e.s1985[i] = hex_val(p[0]) << 4 | hex_val(p[1]);
            p = &p[2..];
            i += 1;
        }
        e.has_cmos = true;
    }

    // ---- 쓰기

    /// 기록 줄을 하나씩 `f(키, 값)` 으로 낸다 (9.0.23 `settings_flush` 의 Env 부분: 묶음 1 → 2 차례, 묶음마다 Env → EnvV → Cmos).
    /// 저장하기 전에 [`EnvStore::save_current`] 를 부른다. `f` 가 `None` 을 돌려주면(자리 부족) 그대로 `None`
    pub fn write_lines(&self, f: &mut dyn FnMut(&str, &[u8]) -> Option<()>) -> Option<()> {
        for set in 0..2 {
            let pre = if set == 1 { "Rs2" } else { "" };
            let mut key = [0u8; 16];
            for (i, e) in self.sets[set][..self.count(set)].iter().enumerate() {
                let mut v = Line::new();
                v.bytes(e.machine.as_str().as_bytes());
                for q in 0..5 {
                    v.byte(b'|');
                    let x = if q == 0 {
                        e.expand
                            .wrapping_add(10i32.wrapping_mul(e.mport))
                            .wrapping_add(100i32.wrapping_mul(e.mflags))
                    } else {
                        e.special[q - 1]
                    };
                    v.num(x as u32);
                }
                let last = (4..SLOTS).rev().find(|&n| e.special[n] != 0).unwrap_or(0);
                if !e.hd.is_empty() || last != 0 {
                    v.byte(b'|');
                    v.bytes(e.hd.as_str().as_bytes());
                }
                if (!e.hd.is_empty() && !e.hd2.is_empty()) || last != 0 {
                    v.byte(b'|');
                    v.bytes(if e.hd.is_empty() {
                        b""
                    } else {
                        e.hd2.as_str().as_bytes()
                    });
                }
                for &sp in e.special.iter().take(last + 1).skip(4) {
                    v.byte(b'|');
                    v.num(sp as u32);
                }
                f(env_key(&mut key, pre, "Env", i), v.get())?;
            }
            for (i, e) in self.sets[set][..self.count(set)].iter().enumerate() {
                if !e.has_v {
                    continue;
                }
                let mut v = Line::new();
                v.bytes(e.machine.as_str().as_bytes());
                v.byte(b'|');
                for (s, d) in e.vhd.iter().enumerate() {
                    if s > 0 {
                        v.byte(b',');
                    }
                    v.bytes(if d.is_empty() {
                        b"-"
                    } else {
                        d.as_str().as_bytes()
                    });
                }
                v.byte(b'|');
                for s in 0..VHD_N {
                    if s > 0 {
                        v.byte(b',');
                    }
                    v.num(e.vmb[s] as u32);
                    v.byte(b':');
                    v.num(e.vkind[s] as u32);
                }
                f(env_key(&mut key, pre, "EnvV", i), v.get())?;
            }
            for (i, e) in self.sets[set][..self.count(set)].iter().enumerate() {
                if !e.has_cmos {
                    continue;
                }
                const HX: &[u8; 16] = b"0123456789ABCDEF";
                let mut v = Line::new();
                v.bytes(e.machine.as_str().as_bytes());
                v.byte(b'|');
                for n in 0..39 {
                    v.byte(HX[usize::from(e.rtc[n / 13][n % 13] & 15)]);
                }
                v.byte(b'|');
                for b in e.s1985 {
                    v.byte(HX[usize::from(b >> 4)]);
                    v.byte(HX[usize::from(b & 15)]);
                }
                f(env_key(&mut key, pre, "Cmos", i), v.get())?;
            }
        }
        Some(())
    }

    // ---- 저장

    /// 9.0.23 `mm_auto_slot_valid`: 자동으로 꽂은 X86 Multimedia 슬롯이 아직 그대로인가 (아니면 −1)
    pub fn mm_auto_valid(snap: &Snap<'_>) -> i32 {
        let mm = msx_core::spcat::setting_of_kind(MM_KIND_MULTIMEDIA);
        match usize::try_from(snap.mm_auto) {
            Ok(n) if n < SLOTS && snap.present[n] && snap.special[n] == mm => snap.mm_auto,
            _ => -1,
        }
    }

    fn copy_specials(e: &mut Env, snap: &Snap<'_>) {
        e.special = snap.special;
        let a = Self::mm_auto_valid(snap);
        if let Ok(n) = usize::try_from(a) {
            e.special[n] = 0; // 프로그램이 자동으로 꽂은 X86 Multimedia 는 적지 않음 (다음에 켰을 때 슬롯을 차지하고 있지 않게)
        }
    }

    /// 9.0.23 `env_save_current`: 지금 기종의 환경을 기록한다 (기종 상태 저장이 꺼져 있으면 아무것도 안 함).
    /// 돌려줌 = 자동 꽂은 Multimedia 슬롯의 새 값(9.0.23 `mm_auto_slot_valid` 가 그 전역을 −1 로 고침)
    pub fn save_current(&mut self, name: &str, snap: &Snap<'_>) -> i32 {
        if !self.any() {
            return snap.mm_auto;
        }
        let mm = Self::mm_auto_valid(snap);
        let set = self.set_index();
        let Some(i) = self.find(set, name, true) else {
            return mm;
        };
        let e = &mut self.sets[set][i];
        e.expand = snap.slot_expand;
        e.mport = snap.mouse_port + 1;
        e.mflags = 8 | i32::from(snap.invx) | i32::from(snap.invy) << 1 | i32::from(snap.lock) << 2;
        Self::copy_specials(e, snap);
        e.hd.set(snap.hd.as_bytes());
        e.hd2.set(snap.hd2.as_bytes());
        e.has_v = snap.vhd.iter().any(|v| !v.0.is_empty());
        for (s, v) in snap.vhd.iter().enumerate() {
            e.vhd[s].set(v.0.as_bytes());
            e.vmb[s] = v.1;
            e.vkind[s] = v.2;
        }
        mm
    }

    /// 9.0.23 `cmos_capture`: 배터리 백업 내용(`rtc` = RTC 블록 1~3 — 기종에 배터리 RTC 가 있을 때, `s1985` = S1985 RAM — 있을 때)이 기록과 다르면 기록하고 `true`.
    /// 둘 다 없으면(`cmos_backed` 거짓) 아무것도 안 함. 기록을 처음 만들 때는 슬롯 확장·특수 카트리지도 지금 값으로 채운다
    pub fn cmos_capture(
        &mut self,
        name: &str,
        rtc: Option<&[[u8; 13]; 3]>,
        s1985: Option<&[u8; 16]>,
        snap: &Snap<'_>,
    ) -> bool {
        if rtc.is_none() && s1985.is_none() {
            return false;
        }
        let any = self.any();
        let set = self.set_index();
        let Some(i) = self.find(set, name, true) else {
            return false;
        };
        let e = &mut self.sets[set][i];
        let r = rtc.copied().unwrap_or([[0; 13]; 3]);
        let s = s1985.copied().unwrap_or([0; 16]);
        if e.has_cmos && r == e.rtc && s == e.s1985 {
            return false;
        }
        if !e.has_cmos {
            e.expand = snap.slot_expand;
            if any {
                Self::copy_specials(e, snap);
            }
        }
        e.has_cmos = true;
        e.rtc = r;
        e.s1985 = s;
        true
    }

    // ---- 적용

    /// `Plan` 에 넘길 `changed` 값 (2026-12-20): 다른 기종을 골라 다시 켠 것(`has_machine`)만 참. 같은 기종 다시 시작(VDP 종류 바꿈, `same_restart`)은 거짓이라 하드 이미지·가상 하드가 이어짐
    pub fn machine_changed(has_machine: bool, same_restart: bool) -> bool {
        has_machine && !same_restart
    }

    /// 9.0.23 `env_apply` 가 하려는 일 (부팅·기종 바꾸기 때). `changed` = 이번이 다른 기종으로 바꾼 것(같은 기종 다시 켜기·부팅은 거짓),
    /// `trpause` = 기종에 turbo R 일시정지 장치가 있음(기록이 없으면 MSX-View 가 마우스를 쓰므로 포트 1), `keep` = 지금 꽂힌 하드 이미지(마스터, 슬레이브)
    pub fn plan<'a>(
        &'a self,
        name: &str,
        changed: bool,
        trpause: bool,
        keep: [&'a str; 2],
    ) -> Plan<'a> {
        let set = self.set_index();
        let e = self.find_ro(set, name);
        let any = self.any();
        let ee = if any { e } else { None };
        let mut p = Plan {
            cmos: e.filter(|e| e.has_cmos),
            expand: ee.map_or(0, |e| e.expand),
            mouse_port: None,
            mouse_flags: None,
            vhd: VhdPlan::Keep,
            special: [-1; SLOTS],
            hd: ["", ""],
        };
        match ee {
            Some(e) if e.mport != 0 => p.mouse_port = Some(e.mport - 1),
            None if trpause => p.mouse_port = Some(1),
            _ => {}
        }
        if let Some(e) = ee.filter(|e| e.mflags & 8 != 0) {
            p.mouse_flags = Some((
                e.mflags & 1 != 0,
                e.mflags >> 1 & 1 != 0,
                e.mflags >> 2 & 1 != 0,
            ));
        }
        p.vhd = match e {
            Some(e) if any && e.has_v => VhdPlan::Set(e),
            _ if changed => VhdPlan::Clear,
            _ => VhdPlan::Keep,
        };
        for n in 0..SLOTS {
            p.special[n] = match e {
                Some(e) if any => special_kind(e.special[n]),
                _ => -1,
            };
        }
        let (mut h1, mut h2) = match e {
            Some(e) if any && !e.hd.is_empty() => (e.hd.as_str(), e.hd2.as_str()),
            _ => (keep[0], keep[1]),
        };
        if changed && any {
            (h1, h2) = e.map_or(("", ""), |e| (e.hd.as_str(), e.hd2.as_str()));
        }
        if !any && changed {
            (h1, h2) = ("", "");
        }
        p.hd = [h1, h2];
        p
    }
}

impl Default for EnvStore {
    fn default() -> Self {
        Self::new()
    }
}

/// X86 Multimedia 의 특수 카트리지 종류 (9.0.23 `MM_KIND_MULTIMEDIA`)
pub const MM_KIND_MULTIMEDIA: i32 = 70;

/// 설정 값 → 종류 (9.0.23 `special_kind`; 꽂지 않는 값은 −1)
pub fn special_kind(code: i32) -> i32 {
    kind_from_setting(code)
}

fn hex_val(c: u8) -> u8 {
    match c {
        b'0'..=b'9' => c - b'0',
        b'A'..=b'F' => c - b'A' + 10,
        b'a'..=b'f' => c - b'a' + 10,
        _ => 0,
    }
}

/// 9.0.23 `ini_long`: 앞의 `-` 하나와 숫자들 (숫자가 아니면 거기서 끝)
fn ini_long(v: &[u8]) -> i64 {
    let (neg, mut v) = match v.first() {
        Some(b'-') => (true, &v[1..]),
        _ => (false, v),
    };
    let mut x = 0i64;
    while let Some(&c) = v.first().filter(|c| c.is_ascii_digit()) {
        x = x.wrapping_mul(10).wrapping_add(i64::from(c - b'0'));
        v = &v[1..];
    }
    if neg { x.wrapping_neg() } else { x }
}

/// `Env3`·`Rs2Env3` 꼴의 키 (`index` 는 0 부터 — 글자로는 1 부터)
fn env_key<'a>(buf: &'a mut [u8; 16], pre: &str, base: &str, index: usize) -> &'a str {
    let mut n = 0;
    for s in [pre.as_bytes(), base.as_bytes(), &[b'1' + index as u8]] {
        buf[n..n + s.len()].copy_from_slice(s);
        n += s.len();
    }
    core::str::from_utf8(&buf[..n]).unwrap_or("")
}

/// 값 한 줄을 만드는 칸 (9.0.23 `v[2 * FE_PATH_MAX + 64]` 에 `str_append`)
struct Line {
    b: [u8; 1024],
    n: usize,
}

impl Line {
    fn new() -> Self {
        Self { b: [0; 1024], n: 0 }
    }
    fn byte(&mut self, c: u8) {
        if self.n < self.b.len() {
            self.b[self.n] = c;
            self.n += 1;
        }
    }
    fn bytes(&mut self, s: &[u8]) {
        for &c in s {
            self.byte(c);
        }
    }
    fn num(&mut self, mut v: u32) {
        let mut t = [0u8; 10];
        let mut n = 0;
        loop {
            t[n] = b'0' + (v % 10) as u8;
            n += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while n > 0 {
            n -= 1;
            self.byte(t[n]);
        }
    }
    fn get(&self) -> &[u8] {
        &self.b[..self.n]
    }
}


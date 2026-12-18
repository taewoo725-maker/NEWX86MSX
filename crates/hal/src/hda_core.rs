// made in Kim.T.W. 수정일 : 2026-12-17
//! HD Audio 의 순수 계산 부분 — 레지스터·펌웨어를 만지지 않아 호스트에서 시험된다 (`hda.rs` 가 쓴다).
//!
//! 근거: Intel HDA 사양 1.0a (연결 목록 range 7.1.2, RIRB 4.4.2, GPIO 7.3.3.22~24, 전원 7.3.3.10) —
//! 문서 `docs\베어메탈_HDA_IOMMU_심층_20261127.md` §8-2·§9-2.

/// 메인 고리 멈춤 감시 (하트비트). 어느 코어에서나 쓸 수 있게 원자 값만 쓴다 — `hda.rs` 가 정적 하나를 두고 쓴다.
///
/// 메인 고리는 프레임마다 [`Watchdog::beat`] 를, 감시하는 쪽(펌웨어 타이머·다른 코어)은 100 ms 안팎마다 [`Watchdog::check`] 를 부른다.
/// 마지막 하트비트가 `hz/6`(≈167 ms) 넘게 지났으면 `check` 가 **한 번만** true — 그때 링을 0 으로 채운다. 하트비트가 다시 오면 처음으로.
pub struct Watchdog {
    last: core::sync::atomic::AtomicU64,
    armed: core::sync::atomic::AtomicBool,
    muted: core::sync::atomic::AtomicBool,
}

impl Watchdog {
    pub const fn new() -> Self {
        Self { last: core::sync::atomic::AtomicU64::new(0), armed: core::sync::atomic::AtomicBool::new(false), muted: core::sync::atomic::AtomicBool::new(false) }
    }
    /// 메인 고리가 살아 있다 (`now` = TSC). 첫 호출부터 감시가 시작된다.
    pub fn beat(&self, now: u64) {
        use core::sync::atomic::Ordering::{Relaxed, Release};
        self.last.store(now, Relaxed);
        self.muted.store(false, Relaxed);
        self.armed.store(true, Release);
    }
    /// 감시 끝 (정상 종료·패닉)
    pub fn disarm(&self) {
        self.armed.store(false, core::sync::atomic::Ordering::Release);
    }
    /// 지금(`now`)이 마지막 하트비트에서 `hz/6` 넘게 지났고 아직 막지 않았으면 true (막은 것으로 표시).
    pub fn check(&self, now: u64, hz: u64) -> bool {
        use core::sync::atomic::Ordering::{AcqRel, Acquire, Relaxed};
        if hz == 0 || !self.armed.load(Acquire) {
            return false;
        }
        now.wrapping_sub(self.last.load(Relaxed)) > hz / 6 && !self.muted.swap(true, AcqRel)
    }
}

impl Default for Watchdog {
    fn default() -> Self {
        Self::new()
    }
}

/// 연결 목록 항목을 모아 range 비트를 풀어 준다.
///
/// 사양: 항목의 최상위 비트(짧은 형 bit7, 긴 형 bit15)가 1 이면 "앞 항목 다음 번호부터 이 번호까지 전부"를 뜻한다.
/// (첫 항목이면 range 를 무시하고 그 번호 하나.) 결과는 `out` 앞에서부터 채우고 넘치면 버린다.
pub struct ConnBuilder<'a> {
    out: &'a mut [u8],
    n: usize,
    prev: Option<u8>,
}

impl<'a> ConnBuilder<'a> {
    pub fn new(out: &'a mut [u8]) -> Self {
        Self { out, n: 0, prev: None }
    }
    /// 항목 하나 (`entry` = 원래 값, `longform` = 긴 형이면 bit15 가 range, 아니면 bit7)
    pub fn push(&mut self, entry: u16, longform: bool) {
        let (mask, rbit) = if longform { (0x7FFFu16, 0x8000u16) } else { (0x7Fu16, 0x80u16) };
        let nid = (entry & mask).min(0xFF) as u8;
        let range = entry & rbit != 0;
        match self.prev {
            Some(p) if range && nid > p => {
                for x in p + 1..=nid {
                    self.add(x);
                }
            }
            _ => self.add(nid),
        }
        self.prev = Some(nid);
    }
    fn add(&mut self, nid: u8) {
        if self.n < self.out.len() {
            self.out[self.n] = nid;
            self.n += 1;
        }
    }
    /// 지금까지 모은 개수
    pub fn len(&self) -> usize {
        self.n
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

/// RIRB 항목의 두 번째 dword(Resp_Ex)가 우리가 기다리는 **응답**인가: 코덱 주소(bit3:0)가 같고 비요청(bit4)이 아니어야 한다.
pub fn rirb_accept(resp_ex: u32, cad: u32) -> bool {
    resp_ex & 0xF == cad & 0xF && resp_ex & 0x10 == 0
}

/// 코덱별 연속 무응답 횟수 — 일정 횟수 넘으면 그 코덱은 죽은 것으로 보고 이후 명령을 시간을 쓰지 않고 건너뛴다
/// (없는 코덱·GPU HDMI 코덱이 verb 마다 100~200 ms 를 먹어 초기화가 수십 초 걸리는 것을 막음).
#[derive(Clone, Copy, Default)]
pub struct DeadCodecs {
    fails: [u8; 16],
    dead: u16,
}

impl DeadCodecs {
    /// 연속 실패가 이 횟수에 닿으면 죽은 것으로 본다
    pub const LIMIT: u8 = 3;
    pub const fn new() -> Self {
        Self { fails: [0; 16], dead: 0 }
    }
    pub fn on_ok(&mut self, cad: u32) {
        self.fails[(cad & 15) as usize] = 0;
    }
    /// 실패를 기록. 이번에 죽은 것으로 바뀌면 true.
    pub fn on_fail(&mut self, cad: u32) -> bool {
        let i = (cad & 15) as usize;
        self.fails[i] = self.fails[i].saturating_add(1);
        if self.fails[i] >= Self::LIMIT && self.dead & (1 << i) == 0 {
            self.dead |= 1 << i;
            return true;
        }
        false
    }
    pub fn is_dead(&self, cad: u32) -> bool {
        self.dead & (1 << (cad & 15)) != 0
    }
    /// 죽은 코덱 마스크 (진단용)
    pub fn mask(&self) -> u16 {
        self.dead
    }
}

/// 코덱 verb 만들기: 코덱 주소·노드·20비트 내용
pub fn verb(cad: u32, nid: u32, payload: u32) -> u32 {
    (cad << 28) | ((nid & 0xFF) << 20) | (payload & 0xF_FFFF)
}

/// GPIO verb 내용 (사양 7.3.3.22~24 쪽 171-172 — 715h = Data, 716h = Enable Mask, 717h = Direction).
/// 출력으로 구동하려면 셋 다 필요: Enable 로 핀을 쓰고, Direction 1 = 출력, Data 로 값.
/// 돌려주는 순서 = 보낼 순서 [Enable, Direction, Data]
pub fn gpio_payloads(mask: u8, dir: u8, data: u8) -> [u32; 3] {
    [0x7_1600 | u32::from(mask), 0x7_1700 | u32::from(dir), 0x7_1500 | u32::from(data)]
}

/// PS(전원 상태) 응답(F05h) 해석
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerState {
    /// 설정된 상태 (bit3:0)
    pub set: u8,
    /// 실제 상태 (bit7:4)
    pub act: u8,
    /// 전환 실패 (bit8, PS-Error)
    pub error: bool,
}

pub fn power_state(r: u32) -> PowerState {
    PowerState { set: (r & 0xF) as u8, act: ((r >> 4) & 0xF) as u8, error: r & 0x100 != 0 }
}

/// 멀티링크 LCAP(비트 0..5 = 6·12·24·48·96·192 MHz 지원)에서 SCF(동기 클럭 주파수) 값을 고른다.
/// 선호 순서: 24 → 48 → 12 → 96 → 192 MHz (Linux `intel_init_lctl` 의 순서, 6 MHz 는 고르지 않음). 지원하는 게 없으면 `None`.
/// 돌려주는 값 = LCTL.SCF(비트 3:0)에 쓸 코드 (= 그 주파수의 LCAP 비트 번호).
pub fn pick_scf(lcap: u32) -> Option<u8> {
    [2u8, 3, 1, 4, 5].into_iter().find(|&b| lcap & (1 << b) != 0)
}

/// 코덱 퀴크 한 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QStep {
    /// GPIO 를 출력으로 구동 (Enable·Direction·Data)
    Gpio { mask: u8, dir: u8, data: u8 },
    /// 기다림 (ms)
    DelayMs(u16),
    /// 코덱 노드에 verb 를 그대로 (노드, 20비트 내용) — Realtek COEF 쓰기(노드 0x20, 5h 인덱스·4h 값) 등
    Verb { nid: u8, payload: u32 },
    /// ALC298 뒤의 스피커 앰프 켜기/끄기 ([`crate::hda_amp`], 값 = 앰프 수)
    AmpsOn(u8),
    AmpsOff(u8),
}

/// 코덱 퀴크: 코덱 ID(벤더 16 + 장치 16)와 서브시스템 ID(F20h, 코덱 구현 ID)가 **둘 다** 맞을 때만 쓴다.
#[derive(Clone, Copy, Debug)]
pub struct Quirk {
    pub vid: u32,
    pub ssid: u32,
    pub name: &'static str,
    /// 코덱을 켠 뒤(AFG D0 직후) 한 번 실행
    pub on_open: &'static [QStep],
    /// 재생을 멈출 때(끝내기·멈춤) 실행 — 스마트 앰프를 끄는 순서용
    pub on_close: &'static [QStep],
}

/// 퀴크 표. 앰프 값은 리눅스가 같은 번호에 쓰는 것. `051E`(16Z90S)만은 리눅스 표에 없어 같은 계열(4개) 값을 넣음 — 2026-12-17 실기(시험 PC 0번)에서 스피커 소리 남 확인.
pub const QUIRKS: &[Quirk] = &[
    amps(0x1854_0488, 4, "LG gram 16Z90R"),
    amps(0x1854_0489, 4, "LG gram 16Z90R-A"),
    amps(0x1854_048A, 4, "LG gram 17ZD90R"),
    amps(0x1854_0554, 2, "LG gram 16Z90TR"),
    amps(0x1854_0490, 4, "LG gram Style 14"),
    amps(0x1854_051E, 4, "LG gram 16Z90S"),
    amps(0x144D_C1AC, 2, "Galaxy Book2 Pro 360"),
    amps(0x144D_C870, 2, "Galaxy Book2 Pro"),
    amps(0x144D_C872, 2, "Galaxy Book2 Pro"),
    amps(0x144D_C886, 4, "Galaxy Book3 Pro"),
    amps(0x144D_C1CA, 4, "Galaxy Book3 Pro 360"),
    amps(0x144D_C1CB, 4, "Galaxy Book3 Pro 360"),
    amps(0x144D_C1CC, 4, "Galaxy Book3 Ultra"),
];

const fn amps(ssid: u32, n: u8, name: &'static str) -> Quirk {
    let (on_open, on_close): (&[QStep], &[QStep]) =
        if n == 2 { (&[QStep::AmpsOn(2)], &[QStep::AmpsOff(2)]) } else { (&[QStep::AmpsOn(4)], &[QStep::AmpsOff(4)]) };
    Quirk { vid: 0x10EC_0298, ssid, name, on_open, on_close }
}

/// (코덱 ID, SSID) 로 퀴크 찾기
pub fn lookup_quirk(table: &[Quirk], vid: u32, ssid: u32) -> Option<&Quirk> {
    table.iter().find(|q| q.vid == vid && q.ssid == ssid)
}

/// 진단 글 모음 (고정 크기, 줄마다 '\n'). 넘치면 뒤를 버림.
pub struct DiagLog<const N: usize> {
    b: [u8; N],
    n: usize,
}

impl<const N: usize> DiagLog<N> {
    pub const fn new() -> Self {
        Self { b: [0; N], n: 0 }
    }
    /// 한 줄 덧붙임 (줄이 통째로 안 들어가면 버림 — 반쪽 줄을 남기지 않는다). 들어갔으면 true.
    pub fn push(&mut self, s: &str) -> bool {
        let s = s.as_bytes();
        if self.n + s.len() + 1 > N {
            return false;
        }
        self.b[self.n..self.n + s.len()].copy_from_slice(s);
        self.n += s.len();
        self.b[self.n] = b'\n';
        self.n += 1;
        true
    }
    pub fn clear(&mut self) {
        self.n = 0;
    }
    /// 줄들 (끝의 '\n' 없이)
    pub fn lines(&self) -> impl Iterator<Item = &str> {
        self.b[..self.n].split(|&c| c == b'\n').filter(|l| !l.is_empty()).map(|l| core::str::from_utf8(l).unwrap_or("?"))
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

impl<const N: usize> Default for DiagLog<N> {
    fn default() -> Self {
        Self::new()
    }
}


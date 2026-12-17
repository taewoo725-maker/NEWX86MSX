// made in Kim.T.W. 수정일 : 2026-12-16
//! MCS-96 CPU (8x9x, Roland CM-32P 가 쓰는 8097 계열 · MV-30 의 80C196KB) — gearmulator 의 `cpu/mcs96` 이식.
//!
//! 원본: gearmulator (GPL-3.0) `source/cpu/mcs96/` 의 cpu · exec · decode · timing · periph.
//! 이식 방식은 원본과 같은 동작(상태 수·인터럽트 순서·타이머)을 그대로 지키되,
//! 아래 점이 다르다.
//!
//! - `no_std`, 힙 없음. 64 KiB 버스는 그냥 `[u8; 65536]` 이고 해독 캐시도 고정 배열이다.
//!   객체가 크므로(약 850 KiB) 호출하는 쪽이 `Box` 로 한 번만 만들고, 스택에는 올리지 않는다.
//! - 콜백·스케줄러 함수 포인터가 없다. 온칩 타이머·직렬·A/D·PWM·감시 타이머의 다음 사건 시각은
//!   작은 고정 표에 적어 두고, [`Mcs96::run`] 이 시각이 되면 직접 처리한다(폴링).
//! - 버스에 붙은 장치 창은 [`Host`] 로 부른다. ROM/RAM 창은 안에서 처리한다.
//! - 8x9x 와 80C196KB 두 종류를 모두 지원한다(시험이 두 종류를 쓰므로). CM-32P 는 8x9x 만 쓴다.
//! - MV-30 처럼 게이트 어레이가 명령 읽기와 데이터 읽기를 다른 뱅크로 보내는 보드를 위한 "뱅크 모드"가 있다
//!   ([`Mcs96::enable_code_banks`]): 해독 캐시를 128 바이트 줄마다 그때의 명령 뱅크 열쇠로 표시해 두고, 열쇠가 바뀐 줄은
//!   다시 해독한다. 포트 1·2 쓰기와 HSO 변화는 그 명령 직후 [`Mcs96::run`] 을 멈춰 보드가 바로 따라가게 한다.
//!   뱅크 모드를 켜지 않은 보드(CM-32P)는 예전과 비트까지 같다.
//!
//! 시간은 "상태"(8x9x 는 발진 3주기) 단위다. CM-32P 는 초당 4,000,000 상태.

mod cpu;
mod decode;
mod exec;
mod periph;
mod serial;
mod timers;

use decode::Cell;

/// 칩 종류.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Variant {
    /// NMOS 8x9x (8095/8096/8098 …, 상태 하나가 발진 3주기). CM-32P 가 쓴다.
    I8x9x,
    /// CHMOS 80C196KB (상태 하나가 발진 2주기, SFR 창·추가 명령·추가 인터럽트).
    Kb80C196,
}

/// 버스에 붙은 장치(창)를 부르는 쪽. 보드가 구현한다.
pub trait Host {
    /// 장치 창 `addr` 읽기.
    fn read8(&mut self, addr: u16) -> u8;
    /// 장치 창 `addr` 쓰기.
    fn write8(&mut self, addr: u16, v: u8);
    /// 직렬 송신기가 한 바이트를 다 내보냈다(MIDI 출력 등).
    fn serial_tx(&mut self, byte: u8);
    /// 장치 창에 닿기 직전, 지금의 상태 수(`now`)를 알려 준다 (장치가 "몇 µs 뒤" 같은 시간을 잴 때). 기본은 무시.
    fn device_time(&mut self, _now: u64) {}
    /// 장치 창에 닿은 직후, 장치가 CPU 핀을 바꿨으면 알려 준다 (C++ 의 인터럽트 콜백 자리). 기본은 없음.
    fn take_pins(&mut self) -> Pins {
        Pins::NONE
    }
    /// 뱅크 모드에서만: 장치 창의 16비트 읽기를 한 번에 (명령·데이터가 모두 장치 창인 보드의 빠른 길). `None` 이면 바이트 둘로 읽는다.
    fn read16(&mut self, _addr: u16) -> Option<u16> {
        None
    }
    /// 뱅크 모드에서만: 명령 바이트를 읽는 중이면 `true` (해독하는 동안 켜졌다 꺼진다).
    fn set_fetch(&mut self, _on: bool) {}
}

/// 장치가 바꾼 CPU 입력 핀 ([`Host::take_pins`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Pins {
    /// 바깥 인터럽트 0 (`(먼저 내림, 수준)`): 먼저 내림이 참이면 낮췄다가 수준을 준다 (올라가는 모서리를 다시 만들기)
    pub ext0: Option<(bool, bool)>,
    /// HSI.0 수준
    pub hsi0: Option<bool>,
    /// 바깥 인터럽트 1 (`(올라간 적 있음, 수준)`): 올라간 적이 있으면 낮췄다가 높여 모서리를 만든 뒤 수준을 준다
    pub ext1: Option<(bool, bool)>,
    /// 포트 0 입력 핀 값
    pub port0: Option<u8>,
    /// 포트 2 입력 핀 값
    pub port2: Option<u8>,
    /// 명령 창 0~3 의 새 뱅크 열쇠 (뱅크 모드)
    pub code_banks: Option<[u16; 4]>,
    /// 해독한 적 있는 물리 주소에 쓰기가 왔다 (뱅크 모드: 그 물리 줄을 해독한 칸을 모두 비운다)
    pub code_written: Option<u32>,
    /// 이 명령 뒤에 `run` 을 멈춘다 (보드가 바로 살펴볼 일이 생김)
    pub stop: bool,
    /// 이 시각(총 상태 수) 뒤 첫 명령 경계에서 `run` 을 끝낸다 (장치가 CPU 를 앞서 돌리다가 줄여야 할 때)
    pub run_limit: Option<u64>,
}

impl Pins {
    /// 바뀐 것 없음
    pub const NONE: Self =
        Self { ext0: None, hsi0: None, ext1: None, port0: None, port2: None, code_banks: None, code_written: None, stop: false, run_limit: None };
}

/// 포트 1 에 쓴 적 있음 ([`Mcs96::take_out_written`])
pub const OUT_PORT1: u8 = 1;
/// 포트 2 에 쓴 적 있음
pub const OUT_PORT2: u8 = 2;
/// HSO 핀이 바뀜
pub const OUT_HSO: u8 = 4;
/// 해독 캐시 줄 수 (128 바이트 단위)
pub const CODE_LINES: usize = LINES;
/// 열쇠가 없는 줄
const NO_KEY: u16 = 0xFFFF;

/// 리셋 뒤 첫 명령 주소.
pub const RESET_PC: u16 = 0x2080;
/// 소프트웨어 트랩(TRAP) 벡터.
pub const SOFTWARE_TRAP_VECTOR: u16 = 0x2010;
/// 정의되지 않은 명령 인터럽트 벡터(KB).
pub const UNIMPLEMENTED_OPCODE_VECTOR: u16 = 0x2012;

/// PSW 비트.
pub(crate) const PSW_ST: u16 = 1 << 8;
pub(crate) const PSW_I: u16 = 1 << 9;
pub(crate) const PSW_X: u16 = 1 << 10;
pub(crate) const PSW_C: u16 = 1 << 11;
pub(crate) const PSW_VT: u16 = 1 << 12;
pub(crate) const PSW_V: u16 = 1 << 13;
pub(crate) const PSW_N: u16 = 1 << 14;
pub(crate) const PSW_Z: u16 = 1 << 15;
pub(crate) const PSW_FLAG_BITS: u16 = 0xFF00;

/// 줄 속성: 아래 3비트가 종류, 0x80 이 "해독된 명령이 들어 있는 RAM 줄".
const K_UNMAPPED: u8 = 0;
const K_RAM: u8 = 1;
const K_ROM: u8 = 2;
const K_DEV: u8 = 3;
const K_MASK: u8 = 7;
const A_CODE: u8 = 0x80;
const LINE_SHIFT: u32 = 7;
const LINES: usize = 512;

/// 사건 종류(다음 시각을 표에 적어 두는 것들).
pub(crate) const EV_TIMER1: usize = 0;
pub(crate) const EV_ADC: usize = 1;
pub(crate) const EV_SERIAL: usize = 2;
pub(crate) const EV_PWM: usize = 3;
pub(crate) const EV_WATCHDOG: usize = 4;
pub(crate) const EV_COUNT: usize = 5;
pub(crate) const NEVER: u64 = u64::MAX;

/// 사건 표: 종류마다 시각과 등록 순서(같은 시각이면 먼저 등록한 것이 먼저).
pub(crate) struct Events {
    pub on: [bool; EV_COUNT],
    pub when: [u64; EV_COUNT],
    pub seq: [u64; EV_COUNT],
    pub next_seq: u64,
}

impl Events {
    const fn new() -> Self {
        Events { on: [false; EV_COUNT], when: [0; EV_COUNT], seq: [0; EV_COUNT], next_seq: 1 }
    }
}

/// CPU 안의 값(레지스터·상태·시간). 앞의 `cpu_` 는 원본의 `Cpu` 에 해당.
pub(crate) struct CpuState {
    pub kb: bool,
    pub variant: Variant,
    pub pc: u16,
    pub psw: u16,
    /// 레지스터 RAM 18h-FFh.
    pub ram: [u8; 232],
    /// 다음 명령 하나는 인터럽트 없이 실행해야 한다.
    pub holdoff: bool,
    pub idle: bool,
    pub power_down: bool,
    /// ADDC/SUBC 의 Z 를 설명서대로 끈끈이(sticky)로 할지(기본: 현재 낱말 기준).
    pub sticky_cz: bool,
    pub illegal_count: u64,
    /// 지금까지 지난 상태 수. 명령 실행 중에는 그 명령이 시작한 시각이다.
    pub cycles: u64,
    /// 지금 조각(slice)이 끝나야 하는 시각.
    pub slice_end: u64,
    /// 조각을 멈추게 하는 조건 비트.
    pub pending: u32,
    pub in_slice: bool,
    pub cut: bool,
    pub resets: u64,
    pub run_end: u64,
}

impl CpuState {
    const fn new(variant: Variant) -> Self {
        CpuState {
            kb: matches!(variant, Variant::Kb80C196),
            variant,
            pc: RESET_PC,
            psw: 0,
            ram: [0xFF; 232],
            holdoff: false,
            idle: false,
            power_down: false,
            sticky_cz: false,
            illegal_count: 0,
            cycles: 0,
            slice_end: 0,
            pending: 0,
            in_slice: false,
            cut: false,
            resets: 0,
            run_end: 0,
        }
    }
}

/// MCS-96 한 대: 버스 + CPU + 온칩 주변장치.
///
/// 크기가 약 850 KiB 라서 `Box` 에 넣어 쓴다. `Mcs96::new` 는 `const fn` 이고,
/// 이미 잡아 둔 자리에서 다시 만들려면 [`Mcs96::init`] 을 쓴다(큰 값을 스택에 올리지 않는다).
pub struct Mcs96 {
    mem: [u8; 65536],
    attr: [u8; LINES],
    cells: [Cell; 65536],
    cpu: CpuState,
    p: periph::Periph,
    ev: Events,
    /// 뱅크 모드 (명령 뱅크 열쇠로 해독 캐시를 가림)
    banked: bool,
    /// 명령 창 0~3 의 지금 열쇠
    fetch_key: [u16; 4],
    /// 줄마다 해독할 때의 열쇠
    line_key: [u16; LINES],
    /// 포트·HSO 출력을 지켜보나 (바뀌면 run 을 멈춤)
    watch_out: bool,
    /// 뱅크 열쇠 → 물리 주소: 열쇠 << 이 값 (MV-30 은 1 KiB 단위라 10)
    bank_shift: u32,
    /// 지켜본 출력 중 바뀐 것 (`OUT_*` 비트)
    out_written: u8,
}

impl Mcs96 {
    /// 새로 만든다(주변장치 값은 리셋 전 기본값). 보드는 곧이어 [`Mcs96::reset`] 을 부른다.
    pub const fn new(variant: Variant) -> Self {
        Mcs96 {
            mem: [0xFF; 65536],
            attr: [K_UNMAPPED; LINES],
            cells: [Cell::ZERO; 65536],
            cpu: CpuState::new(variant),
            p: periph::Periph::new(variant),
            ev: Events::new(),
            banked: false,
            fetch_key: [NO_KEY; 4],
            line_key: [NO_KEY; LINES],
            watch_out: false,
            bank_shift: 0,
            out_written: 0,
        }
    }

    /// 이미 있는 객체를 `new` 와 똑같은 처음 상태로 되돌린다. 큰 임시 값을 만들지 않는다.
    pub fn init(&mut self, variant: Variant) {
        self.mem.fill(0xFF);
        self.attr.fill(K_UNMAPPED);
        self.cells.fill(Cell::ZERO);
        self.cpu = CpuState::new(variant);
        self.p = periph::Periph::new(variant);
        self.ev = Events::new();
        self.banked = false;
        self.fetch_key = [NO_KEY; 4];
        self.line_key = [NO_KEY; LINES];
        self.watch_out = false;
        self.bank_shift = 0;
        self.out_written = 0;
    }

    // --- 뱅크 모드 (MV-30) -----------------------------------------------------------------

    /// 뱅크 모드를 켠다: 명령 창 4 개(16 KiB)마다 뱅크 열쇠를 두고, 포트 1·2·HSO 출력이 바뀌면 `run` 을 그 명령 뒤에 멈춘다.
    /// 장치 창 16비트 읽기는 [`Host::read16`], 해독 중 표시는 [`Host::set_fetch`] 로 간다.
    /// 뱅크 열쇠 `k` 인 창의 물리 시작 주소는 `k << bank_shift`.
    pub fn enable_code_banks(&mut self, bank_shift: u32) {
        self.banked = true;
        self.watch_out = true;
        self.bank_shift = bank_shift;
    }

    /// 뱅크 모드를 켜되 포트·HSO 출력은 지켜보지 않는다 (명령 뱅크만 가리는 보드 — LA 보드)
    pub fn enable_code_banks_unwatched(&mut self, bank_shift: u32) {
        self.banked = true;
        self.watch_out = false;
        self.bank_shift = bank_shift;
    }

    /// 물리 주소 `phys` 에 쓰기가 왔다: 그 128 바이트 물리 줄을 (어느 창·어느 열쇠로든) 해독해 둔 칸을 비운다
    pub fn invalidate_code_physical(&mut self, phys: u32) {
        let target = phys >> LINE_SHIFT;
        for l in 0..LINES {
            let k = self.line_key[l];
            if k == NO_KEY {
                continue;
            }
            let base = (u32::from(k) << self.bank_shift).wrapping_add(((l as u32) << LINE_SHIFT) & 0x3FFF);
            if base >> LINE_SHIFT == target {
                self.invalidate_line(l);
            }
        }
    }

    /// 지금 PC (명령 실행 중에는 다음 명령 주소)
    pub fn pc(&self) -> u16 {
        self.cpu.pc
    }

    /// 명령 창 `window`(0~3) 의 뱅크 열쇠를 바꾼다. 다음 명령부터 그 열쇠로 해독한 칸만 쓴다.
    pub fn set_code_bank(&mut self, window: usize, key: u16) {
        self.fetch_key[window & 3] = key;
    }

    /// 줄마다 해독할 때의 열쇠 (보드가 램 쓰기로 어느 줄이 낡았는지 찾을 때)
    pub fn line_keys(&self) -> &[u16; LINES] {
        &self.line_key
    }

    /// 줄 `line`(128 바이트) 의 해독 칸을 비운다 (그 줄로 이어지는 앞 명령까지)
    pub fn invalidate_line(&mut self, line: usize) {
        if line < LINES {
            self.invalidate_range((line as u32) << LINE_SHIFT, 1 << LINE_SHIFT);
        }
    }

    /// 지켜본 출력 중 바뀐 것 (`OUT_PORT1`·`OUT_PORT2`·`OUT_HSO` 비트) 을 가져가고 지운다
    pub fn take_out_written(&mut self) -> u8 {
        core::mem::take(&mut self.out_written)
    }

    /// 출력이 바뀌었다: 뱅크 모드면 표시하고 지금 명령 뒤에 `run` 을 멈춘다
    pub(crate) fn out_event(&mut self, bit: u8) {
        if !self.watch_out {
            return;
        }
        self.out_written |= bit;
        let now = self.cpu.cycles;
        if self.cpu.run_end > now {
            self.cpu.run_end = now;
        }
        self.cut_slice(now);
    }

    /// 명령을 꺼내기 전: 이 줄을 해독할 때의 열쇠가 지금 창의 열쇠와 다르면 줄을 비운다
    #[inline]
    pub(crate) fn check_code_line(&mut self, pc: u16) {
        let l = (pc >> LINE_SHIFT) as usize;
        let k = self.fetch_key[(pc >> 14) as usize];
        if self.line_key[l] != k {
            self.line_key[l] = k;
            let s = l << LINE_SHIFT;
            self.cells[s..s + (1 << LINE_SHIFT)].fill(Cell::ZERO);
        }
    }

    /// 핀 값 묶음을 CPU 에 넣는다 (보드가 CPU 밖에서 장치를 돌린 뒤)
    pub fn apply_pin_set(&mut self, p: Pins) {
        if let Some((low_first, level)) = p.ext0 {
            if low_first {
                self.set_external_interrupt_input(0, false);
            }
            self.set_external_interrupt_input(0, level);
        }
        if let Some(l) = p.hsi0 {
            self.set_hsi_input(0, l);
        }
        if let Some((rose, level)) = p.ext1 {
            if rose {
                self.set_external_interrupt_input(1, false);
                self.set_external_interrupt_input(1, true);
            }
            self.set_external_interrupt_input(1, level);
        }
        if let Some(v) = p.port0 {
            self.set_port_input(0, v);
        }
        if let Some(v) = p.port2 {
            self.set_port_input(2, v);
        }
        if let Some(b) = p.code_banks {
            self.fetch_key = b;
        }
        if let Some(a) = p.code_written {
            self.invalidate_code_physical(a);
        }
        if p.stop {
            self.out_event(0);
        }
        if let Some(at) = p.run_limit {
            self.cpu.run_end = self.cpu.run_end.min(at);
            self.cut_slice(at);
        }
    }

    pub fn variant(&self) -> Variant {
        self.cpu.variant
    }

    // --- 버스 배치 (128바이트 단위) ----------------------------------------------

    fn map(&mut self, addr: u16, len: u32, kind: u8) {
        let first = (addr as u32) >> LINE_SHIFT;
        let last = ((addr as u32 + len) >> LINE_SHIFT).min(LINES as u32);
        let mut l = first;
        while l < last {
            self.attr[l as usize] = kind;
            l += 1;
        }
        let start = first << LINE_SHIFT;
        let end = last << LINE_SHIFT;
        if kind == K_RAM && end > start {
            self.mem[start as usize..end as usize].fill(0);
        }
        if end > start {
            self.invalidate_range(start, end - start);
        }
    }

    /// 램 창 (내용은 0 으로 지운다). 주소와 길이는 128 의 배수여야 한다.
    pub fn map_ram(&mut self, addr: u16, len: u32) {
        self.map(addr, len, K_RAM);
    }

    /// 롬 창 (쓰기는 무시). 내용은 [`Mcs96::load`] 로 넣는다.
    pub fn map_rom(&mut self, addr: u16, len: u32) {
        self.map(addr, len, K_ROM);
    }

    /// 장치 창: 읽기·쓰기를 [`Host`] 로 보낸다.
    pub fn map_device(&mut self, addr: u16, len: u32) {
        self.map(addr, len, K_DEV);
    }

    /// 배치와 상관없이 메모리 안에 바이트를 채운다(롬 이미지 넣기). 64 KiB 를 넘는 부분은 버린다.
    pub fn load(&mut self, addr: u16, data: &[u8]) {
        let a = addr as usize;
        let n = data.len().min(0x10000 - a);
        self.mem[a..a + n].copy_from_slice(&data[..n]);
        self.invalidate_range(addr as u32, n as u32);
    }

    /// 보드가 램을 직접 지울 때 쓰는 변경 가능한 조각. 그 범위의 해독 캐시는 미리 비운다.
    /// 길이는 64 KiB 안으로 줄여 준다.
    pub fn ram_slice_mut(&mut self, addr: u16, len: u32) -> &mut [u8] {
        let a = addr as usize;
        let n = (len as usize).min(0x10000 - a);
        self.invalidate_range(addr as u32, n as u32);
        &mut self.mem[a..a + n]
    }

    /// 읽기 전용으로 메모리를 본다(시험·진단용).
    pub fn mem(&self) -> &[u8; 65536] {
        &self.mem
    }

    // --- 해독 캐시 -----------------------------------------------------------------

    /// `[addr, addr+len)` 와 겹칠 수 있는 해독 칸을 비운다. 앞쪽 6바이트에서 시작한 명령도 겹칠 수 있다.
    pub(crate) fn invalidate_range(&mut self, addr: u32, len: u32) {
        let start = addr.saturating_sub(6) as usize;
        let end = ((addr as u64 + len as u64).min(0x10000)) as usize;
        if start < end {
            self.cells[start..end].fill(Cell::ZERO);
        }
    }

    /// 해독된 명령 전체를 버린다.
    pub fn invalidate_all(&mut self) {
        self.cells.fill(Cell::ZERO);
    }

    /// 해독한 줄을 표시해 두었다가, 그 줄에 쓰기가 오면 그 줄의 해독 칸을 비운다.
    fn mark_code(&mut self, a: u16) {
        let l = (a >> LINE_SHIFT) as usize;
        if self.attr[l] & K_MASK == K_RAM {
            self.attr[l] |= A_CODE;
        }
    }

    fn code_line_written(&mut self, a: u16) {
        self.invalidate_range((a & !0x7F) as u32, 128);
        let l = (a >> LINE_SHIFT) as usize;
        self.attr[l] &= !A_CODE;
    }

    // --- 버스 읽기·쓰기 (레지스터 파일 0100h 아래는 따로, cpu.rs) ---------------------

    pub(crate) fn bus_read8(&mut self, host: &mut dyn Host, a: u16) -> u8 {
        let k = self.attr[(a >> LINE_SHIFT) as usize] & K_MASK;
        if k == K_RAM || k == K_ROM {
            self.mem[a as usize]
        } else if k == K_DEV {
            host.device_time(self.cpu.cycles);
            let v = host.read8(a);
            self.apply_pins(host);
            v
        } else {
            0xFF
        }
    }

    /// 장치가 바꾼 핀을 CPU 에 넣는다.
    fn apply_pins(&mut self, host: &mut dyn Host) {
        let p = host.take_pins();
        self.apply_pin_set(p);
    }

    pub(crate) fn bus_write8(&mut self, host: &mut dyn Host, a: u16, v: u8) {
        let at = self.attr[(a >> LINE_SHIFT) as usize];
        match at & K_MASK {
            K_RAM => {
                self.mem[a as usize] = v;
                if at & A_CODE != 0 {
                    self.code_line_written(a);
                }
            }
            K_DEV => {
                host.device_time(self.cpu.cycles);
                host.write8(a, v);
                self.apply_pins(host);
            }
            _ => {}
        }
    }

    pub(crate) fn bus_read16(&mut self, host: &mut dyn Host, a: u16) -> u16 {
        let k = self.attr[(a >> LINE_SHIFT) as usize] & K_MASK;
        if (k == K_RAM || k == K_ROM) && (a & 0x7F) != 0x7F {
            let i = a as usize;
            u16::from_le_bytes([self.mem[i], self.mem[i + 1]])
        } else if let Some(v) = if self.banked && k == K_DEV { host.read16(a) } else { None } {
            self.apply_pins(host);
            v
        } else {
            let lo = self.bus_read8(host, a) as u16;
            let hi = self.bus_read8(host, a.wrapping_add(1)) as u16;
            lo | (hi << 8)
        }
    }

    pub(crate) fn bus_write16(&mut self, host: &mut dyn Host, a: u16, v: u16) {
        let at = self.attr[(a >> LINE_SHIFT) as usize];
        if at & K_MASK == K_RAM && (a & 0x7F) != 0x7F {
            let i = a as usize;
            let b = v.to_le_bytes();
            self.mem[i] = b[0];
            self.mem[i + 1] = b[1];
            if at & A_CODE != 0 {
                self.code_line_written(a);
            }
        } else {
            self.bus_write8(host, a, v as u8);
            self.bus_write8(host, a.wrapping_add(1), (v >> 8) as u8);
        }
    }
}

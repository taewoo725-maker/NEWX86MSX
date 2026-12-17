// made in Kim.T.W. 수정일 : 2026-12-13
//! XV-3080 메인보드(Miig5)를 GM 음원으로 — SH7042A CPU · 프로그램 롬 · XP 음원 칩 둘 · 게이트 어레이(TC160G22AF, SC-8850 과 같은 칩)를 묶는다.
//! gearmulator `88emu` 의 `boards/miig5.cpp` · `miig5.h` 이식 (GPL-3.0). MIDI 입력 늦춤은 `synthLib/midiRateLimiter.cpp` ([`super::midi_in`]).
//! 부품(`sc8850::sh2` 의 SH7042, `sc88::xp`, `sc8850::lcd::Tc160g22af`, `jv1080::lcd::Lcd`)은 이미 옮겨 둔 것을 쓴다.
//!
//! 주소 지도:
//! - 00000000 온칩 ROM 256 KiB · 00200000 XP0 레지스터 (0x4000 마다 되풀이) · 00280000 XP1 레지스터
//! - 00400000 CS1 램 4 MiB · 006C0000 게이트 어레이 (아래 7비트) · 00800000 전지 SRAM 512 KiB (00C00000 까지 되풀이)
//! - 00D00000 프로그램 롬 2 MiB · 01000000 DRAM 4 MiB · FFFFF000 온칩 RAM 4 KiB
//!
//! 인터럽트: 게이트 어레이 → IRQ0 (키·인코더·1 kHz 틱·10 Hz 액티브 센싱, 원천 레지스터 0x40 을 읽으면 펄스가 끝나고 다음 원천이 새 펄스),
//! XP0 → IRQ1, XP1 → IRQ2. MIDI 입출력은 CPU 의 SCI0.
//! 화면(2 줄 × 40 글자): 원본은 만들지 않았다 — DMAC 채널 0 이 외부 요청으로 게이트 어레이의 0x38(명령)·0x39(자료)에 한 바이트씩 쓰는 것을
//! DREQ0 펄스(1320 상태에 하나)로 흘려 보낼 뿐이다. 우리는 그 두 레지스터에 쓰인 바이트를 [`Lcd`] 에 먹여 글자를 따라간다 (소리와 무관).
//!
//! 앞면이 없다: 원본처럼 정해진 시간표로 키를 누른다 (8 초 기다림 → 원하면 펌웨어의 공장 초기화 → GM 키). 원본은 생성자 안에서 다 돌리지만
//! 여기서는 [`Xv3080::render_sample`] 이 표본마다 한 걸음씩 밟는다. 끝나기 전(`booted() == false`)에 들어온 MIDI 는 줄에서 기다린다.
//!
//! 힙이 없다: [`Xv3080`] 은 크므로 호출 쪽이 한 번 놓는다 (`new` 는 `const`). 롬(CPU 256 KiB · 프로그램 2 MiB · 풀어 둔 웨이브 32 MiB)은
//! 호출 쪽이 들고 있다가 빌려 준다 ([`BoardRoms`]). 웨이브 롬은 이미 풀린 그림이다 (88emu 목록의 "decoded" MD5 와 같음).
//!
//! 원본과 다른 점:
//! - 스케줄러 대신 보드가 사건 시각(틱·액티브 센싱·앞면 훑기·화면 DMA)을 들고 그 시각에서 CPU 를 끊어 처리한다 (처리 시각은 같다).
//! - 두 XP 의 일은 [`ParRun`] 으로 두 코어에 나눌 수 있다 (비트까지 같다): 목소리 준비는 칩마다 (`Xp::step_voices` 둘),
//!   이은 DSP 는 칩마다 한 코어씩 돌고 상대가 낼 A 줄 낱말을 읽을 칸에서만 상대를 기다린다 (`Xp::step_linked_dsp_par`, 2026-12-13).
//!   CPU(SH-2) 는 다음 표본이 XP 의 IRQ 선과 레지스터를 보므로 나눌 수 없다 — 그래서 이 보드는 일꾼 둘(렌더 + 도우미 하나)까지만 쓴다.
//! - 바깥 램(CS1·DRAM)은 펌웨어가 쓰는 앞부분만 들고 있다 ([`RAM_KEPT`] 3 MiB·2 MiB, 밖은 읽으면 0·쓰면 버림).
//! - MIDI 출력은 `std::vector` 대신 고정 링 (1024 바이트, 가득 차면 버림).

use super::midi_in::MidiIn;
use crate::jv1080::board::{Ring, MIDI_OUT_CAP};
use crate::jv1080::lcd::Lcd;
use crate::sc8850::lcd::Tc160g22af;
use crate::sc8850::par::ParRun;
use crate::sc8850::sh2::bus::{CLS_CS0, CLS_CS1, CLS_CS2, CLS_CS3, CLS_DRAM};
use crate::sc8850::sh2::dmac::RS_SHIFT;
use crate::sc8850::sh2::{ChipModel, Host, Machine, Pins, Port7042};
use crate::sc88::xp::{LinkBoard, PhysicalWaveRomWidth, SerialBus, WaveRoms, Xp, WAVE_CHIP_SELECTS};

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 클럭 (Hz)
pub const CPU_CLOCK_HZ: u32 = 33_000_000;
/// CPU 온칩 롬 크기
pub const CPU_ROM_SIZE: usize = 0x4_0000;
/// 프로그램 롬 크기
pub const PROGRAM_ROM_SIZE: usize = 0x20_0000;
/// 풀어 둔 웨이브 롬 (앞 16 MiB 는 XP 칩 선택선 0, 뒤는 1)
pub const WAVE_SIZE: usize = 0x200_0000;
/// 전지 SRAM 크기
pub const SRAM_SIZE: usize = 0x8_0000;
/// 바깥 램에서 실제로 들고 있는 앞부분: CS1 (4 MiB 중), DRAM (4 MiB 중). 2026-12-13 PC 시험: 펌웨어는 켜고 연주하는 동안
/// CS1 은 0x240001, DRAM 은 0x200000 까지만 쓴다 (DRAM 은 2 MiB 를 지우고 쓴다). 밖은 읽으면 0 (쓴 적 없는 램과 같음)·쓰면 버림.
/// 시험 `xv3080_boots_to_gm_mode`·`xv3080_gm_note_and_drum` 이 [`Xv3080::ram_extent`] 로 넘지 않는지 본다
pub const RAM_KEPT: [usize; 2] = [0x30_0000, 0x20_0000];

const XP_BASE: u32 = 0x0020_0000;
const XP_WINDOW: u32 = 0x8_0000;
const CS1_BASE: u32 = 0x0040_0000;
const CS1_SIZE: u32 = 0x40_0000;
const GA_BASE: u32 = 0x006C_0000;
const GA_SIZE: u32 = 0x1000;
const SRAM_BASE: u32 = 0x0080_0000;
const SRAM_SPAN: u32 = 0x40_0000;
const PROGRAM_BASE: u32 = 0x00D0_0000;
const DRAM_BASE: u32 = 0x0100_0000;
const DRAM_SIZE: u32 = 0x40_0000;
const ONCHIP_RAM_BASE: u32 = 0xFFFF_F000;
const ONCHIP_RAM_SIZE: usize = 0x1000;

const IRQ_GATE_ARRAY: usize = 0;
const IRQ_XP0: u8 = 1;
const IRQ_XP1: u8 = 2;

/// 주기 원천. 펌웨어는 IRQ0 을 풀기 직전 레지스터 0x3F 에서 켠다 (비트 0 = 1 kHz 틱, 비트 1 = 원천 7), 키·인코더는 0x3E.
/// 원천 7 의 10 Hz 가 펌웨어의 액티브 센싱 일이 기대하는 박자다.
const SOURCE_ACTIVE_SENSING: u8 = 7;
const SOURCE_TICK: u8 = 9;
const GA_SOURCE_ENABLES: u16 = 0x3e;
const GA_TIMER_ENABLES: u16 = 0x3f;
const TICK_STATES: u64 = (CPU_CLOCK_HZ / 1000) as u64;
const ACTIVE_SENSING_STATES: u64 = (CPU_CLOCK_HZ / 10) as u64;
const PANEL_SCAN_STATES: u64 = (CPU_CLOCK_HZ / 120) as u64;
/// 화면 명령 하나에 DREQ0 펄스 하나, 약 40 us
const LCD_DMA_BYTE_STATES: u64 = 1320;

/// 앞면 키 코드 (스위치 행렬 행 * 8 + 열). 게이트 어레이는 누름을 비트 7 로, 뗌을 그 없이 알린다
pub mod key {
    pub const GM: u8 = 0x04;
    pub const UTILITY: u8 = 0x17;
    pub const DEC: u8 = 0x1a;
    pub const CURSOR_RIGHT: u8 = 0x1c;
    pub const CURSOR_DOWN: u8 = 0x23;
    pub const ENTER: u8 = 0x26;
}

const KEY_HOLD: u32 = SAMPLE_RATE * 40 / 1000;
const KEY_GAP: u32 = SAMPLE_RATE * 160 / 1000;
/// 아날로그 입력은 모두 건강한 전지 값
const ADC_BATTERY: u16 = 0x266;
/// 포트 E: 안 이은 핀은 낮음, PE14·PE15 만 끌어올림
const PORT_E_INPUT: u32 = 0xc000;
/// 앞면 키 줄 (원본 `std::deque`)
const KEY_QUEUE: usize = 64;

const NONE: u64 = u64::MAX;

// ---------------------------------------------------------------------------------------------
// 롬
// ---------------------------------------------------------------------------------------------

/// 보드가 빌려 쓰는 롬 모음
#[derive(Clone, Copy)]
pub struct BoardRoms<'a> {
    /// CPU 온칩 롬 256 KiB
    pub cpu: &'a [u8],
    /// 프로그램 롬 2 MiB
    pub program: &'a [u8],
    /// 풀어 둔 웨이브 롬 32 MiB
    pub wave: &'a [u8],
}

impl BoardRoms<'_> {
    /// XP 가 보는 웨이브 롬: 앞 16 MiB 를 칩 선택선 0, 뒤 16 MiB 를 1 에 (두 XP 가 같은 롬)
    fn waves(&self) -> WaveRoms<'_> {
        let mut cs: [&[u8]; WAVE_CHIP_SELECTS] = [&[]; WAVE_CHIP_SELECTS];
        let half = WAVE_SIZE / 2;
        if self.wave.len() >= WAVE_SIZE {
            cs[0] = &self.wave[..half];
            cs[1] = &self.wave[half..WAVE_SIZE];
        }
        WaveRoms { cs }
    }
}

// ---------------------------------------------------------------------------------------------
// 켜는 시간표 (원본 `boot`)
// ---------------------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    /// 표본 n 개를 돈다
    Wait(u32),
    /// 키 코드 (누름은 비트 7) 를 줄에 넣는다
    Key(u8),
}

/// 키 한 번 누르고 떼기 (원본 `tap`)
const fn tap(code: u8) -> [Step; 4] {
    [Step::Key(code | 0x80), Step::Wait(KEY_HOLD), Step::Key(code), Step::Wait(KEY_GAP)]
}

const INTRO: [Step; 1] = [Step::Wait(8 * SAMPLE_RATE)];
/// UTILITY, 둘째 쪽으로 내려가 오른쪽으로 FACTORY RESET, ENTER. 빈 전지 SRAM 에서는 둘째 ENTER 가 "Internal Write Protect" 로 비켜 가고
/// DEC 가 그것을 끈다; ENTER 로 돌아와 두 번 더 눌러 확인·실행. 보호가 이미 꺼져 있으면 남는 키는 확인·연주 화면에 떨어져 아무 일도 안 한다.
/// 초기화는 3 초 남짓 돌고 COMPLETED 를 보인 뒤 연주 화면으로 간다.
const FACTORY_STEPS: usize = 11 * 4 + 1;
const fn factory_steps() -> [Step; FACTORY_STEPS] {
    let keys = [
        key::UTILITY,
        key::CURSOR_DOWN,
        key::CURSOR_RIGHT,
        key::CURSOR_RIGHT,
        key::CURSOR_RIGHT,
        key::ENTER,
        key::ENTER,
        key::DEC,
        key::ENTER,
        key::ENTER,
        key::ENTER,
    ];
    let mut s = [Step::Wait(0); FACTORY_STEPS];
    let mut i = 0;
    while i < keys.len() {
        let t = tap(keys[i]);
        let mut j = 0;
        while j < 4 {
            s[i * 4 + j] = t[j];
            j += 1;
        }
        i += 1;
    }
    s[FACTORY_STEPS - 1] = Step::Wait(5 * SAMPLE_RATE);
    s
}
const FACTORY: [Step; FACTORY_STEPS] = factory_steps();
const GM_MODE: [Step; 5] = {
    let t = tap(key::GM);
    [t[0], t[1], t[2], t[3], Step::Wait(SAMPLE_RATE)]
};

/// 시간표 한 칸 (`factory` 이면 공장 초기화를 사이에 넣는다). 끝을 넘으면 `None`.
fn boot_step(factory: bool, index: usize) -> Option<Step> {
    let mut i = index;
    if i < INTRO.len() {
        return Some(INTRO[i]);
    }
    i -= INTRO.len();
    if factory {
        if i < FACTORY.len() {
            return Some(FACTORY[i]);
        }
        i -= FACTORY.len();
    }
    GM_MODE.get(i).copied()
}

/// 시간표 전체 길이 (표본) — 시험·진행 표시용
pub fn boot_samples(factory: bool) -> u64 {
    let mut total = 0u64;
    let mut i = 0;
    while let Some(s) = boot_step(factory, i) {
        if let Step::Wait(n) = s {
            total += u64::from(n);
        }
        i += 1;
    }
    total
}

// ---------------------------------------------------------------------------------------------
// 게이트 어레이 (원천 고르기는 보드 몫, 원본 `gateArrayRead`·`raiseSource`·`deliverKey`)
// ---------------------------------------------------------------------------------------------

struct Ga {
    regs: Tc160g22af,
    /// 걸려 있는 원천 비트
    pending: u16,
    keys: [u8; KEY_QUEUE],
    key_head: usize,
    key_len: usize,
    /// 펌웨어가 키 자료를 아직 안 읽었다 (다음 키를 붙들어 둔다)
    key_busy: bool,
    lcd: Lcd,
    /// CPU 핀에 이미 전한 높낮이, 그 뒤 선이 한 번 내려갔나
    reported: bool,
    fell: bool,
}

impl Ga {
    const fn new() -> Self {
        Self {
            regs: Tc160g22af::new(),
            pending: 0,
            keys: [0; KEY_QUEUE],
            key_head: 0,
            key_len: 0,
            key_busy: false,
            lcd: Lcd::new(),
            reported: false,
            fell: false,
        }
    }

    fn reset(&mut self) {
        self.regs.reset();
        self.pending = 0;
        self.key_head = 0;
        self.key_len = 0;
        self.key_busy = false;
        self.fell = self.reported;
    }

    fn set_level(&mut self, l: bool) {
        if self.regs.irq_level() && !l {
            self.fell = true;
        }
        self.regs.set_irq_level(l);
    }

    /// CPU 핀에 전할 변화: (펄스 — 내렸다 다시 올림, 새 높낮이)
    fn take_change(&mut self) -> (bool, Option<bool>) {
        let l = self.regs.irq_level();
        let pulse = self.fell && l && self.reported;
        let change = (l != self.reported).then_some(l);
        self.reported = l;
        self.fell = false;
        (pulse, change)
    }

    fn read(&mut self, offset: u32) -> u8 {
        let reg = Tc160g22af::register_index(offset as u16);
        match reg {
            Tc160g22af::REGISTER_IRQ_SOURCE => {
                // 걸린 원천 중 가장 높은 것. 읽으면 지금 펄스가 끝나고 남은 원천이 새 펄스를 연다 (모서리 감지 IRQ0 도 본다)
                let mut source = 15u8;
                while source > 0 && self.pending & (1 << source) == 0 {
                    source -= 1;
                }
                self.pending &= !(1u16 << source);
                self.set_level(false);
                if self.pending != 0 {
                    self.set_level(true);
                }
                return source;
            }
            // 게이트 어레이에 바로 이은 스위치들: 눌린 것 없음
            0x3a | 0x3b => return 0xff,
            Tc160g22af::REGISTER_KEY_DATA => self.key_busy = false,
            _ => {}
        }
        self.regs.read(u16::from(reg))
    }

    fn write(&mut self, offset: u32, v: u8) {
        let reg = Tc160g22af::register_index(offset as u16);
        match reg {
            Tc160g22af::REGISTER_LCD_COMMAND => self.lcd.command(v),
            Tc160g22af::REGISTER_LCD_DATA => self.lcd.data(v),
            _ => {}
        }
        self.regs.write(u16::from(reg), v);
    }

    fn raise(&mut self, source: u8) {
        let enabled = match source {
            Tc160g22af::IRQ_SOURCE_KEY => self.regs.read(GA_SOURCE_ENABLES) & 1 != 0,
            Tc160g22af::IRQ_SOURCE_ENCODER => self.regs.read(GA_SOURCE_ENABLES) & 2 != 0,
            SOURCE_TICK => self.regs.read(GA_TIMER_ENABLES) & 1 != 0,
            SOURCE_ACTIVE_SENSING => self.regs.read(GA_TIMER_ENABLES) & 2 != 0,
            _ => true,
        };
        if !enabled {
            return;
        }
        self.pending |= 1 << source;
        self.set_level(true);
    }

    fn push_key(&mut self, code: u8) {
        if self.key_len < KEY_QUEUE {
            self.keys[(self.key_head + self.key_len) % KEY_QUEUE] = code;
            self.key_len += 1;
        }
    }

    /// 앞면 훑기: 펌웨어가 지난 키를 읽었으면 다음 키를 낸다
    fn deliver_key(&mut self) {
        if self.key_busy || self.key_len == 0 {
            return;
        }
        let code = self.keys[self.key_head];
        self.key_head = (self.key_head + 1) % KEY_QUEUE;
        self.key_len -= 1;
        self.regs.write(u16::from(Tc160g22af::REGISTER_KEY_DATA), code);
        self.key_busy = true;
        self.raise(Tc160g22af::IRQ_SOURCE_KEY);
    }
}

// ---------------------------------------------------------------------------------------------
// 메모리와 버스
// ---------------------------------------------------------------------------------------------

/// 보드가 가진 램
struct Mem {
    cs1: [u8; RAM_KEPT[0]],
    dram: [u8; RAM_KEPT[1]],
    sram: [u8; SRAM_SIZE],
    onchip: [u8; ONCHIP_RAM_SIZE],
    /// 쓴 적 있는 가장 높은 곳 + 1 (CS1, DRAM) — 시험용
    extent: [u32; 2],
}

impl Mem {
    const fn new() -> Self {
        Self {
            cs1: [0; RAM_KEPT[0]],
            dram: [0; RAM_KEPT[1]],
            sram: [0; SRAM_SIZE],
            onchip: [0; ONCHIP_RAM_SIZE],
            extent: [0; 2],
        }
    }
}

/// CPU 버스에 붙은 것들 ([`Host`] 를 구현) — 한 번 달릴 때마다 보드의 칸을 빌려 만든다
struct Bus<'a> {
    ga: &'a mut Ga,
    mem: &'a mut Mem,
    xp: &'a mut [Xp; 2],
    midi_out: &'a mut Ring<MIDI_OUT_CAP>,
    cpu_rom: &'a [u8],
    program: &'a [u8],
    waves: WaveRoms<'a>,
}

/// 큰 끝 N 바이트 읽기 (범위 밖은 0 — 들고 있지 않은 램은 쓴 적 없는 램)
#[inline(always)]
fn be<const N: usize>(s: &[u8], off: usize) -> u32 {
    if off + N > s.len() {
        return 0;
    }
    let mut v = 0u32;
    let mut i = 0;
    while i < N {
        v = (v << 8) | s[off + i] as u32;
        i += 1;
    }
    v
}

/// 큰 끝 N 바이트 쓰기 (범위를 벗어나면 무시)
#[inline(always)]
fn put<const N: usize>(s: &mut [u8], off: usize, v: u32) {
    if off + N > s.len() {
        return;
    }
    let mut i = 0;
    while i < N {
        s[off + i] = (v >> (8 * (N - 1 - i))) as u8;
        i += 1;
    }
}

impl Bus<'_> {
    #[inline(always)]
    fn read_n<const N: usize>(&mut self, a: u32) -> u32 {
        match a >> 16 {
            0x0000..=0x0003 => be::<N>(self.cpu_rom, a as usize),
            0x0020..=0x002f => {
                let xp = &mut self.xp[((a - XP_BASE) / XP_WINDOW) as usize];
                let lo = (a & 0x3fff) as u16;
                if N == 1 {
                    return u32::from(xp.host_read8(lo, &self.waves));
                }
                // XP 는 16비트 레지스터를 한 번에 읽는다 (긴낱말은 둘)
                let mut v = 0u32;
                let mut i = 0;
                while i < N {
                    v = (v << 16) | u32::from(xp.host_read(lo.wrapping_add(i as u16) & 0x3fff, &self.waves));
                    i += 2;
                }
                v
            }
            0x006c if a & 0xffff < GA_SIZE => {
                let mut v = 0u32;
                for i in 0..N {
                    v = (v << 8) | u32::from(self.ga.read(a + i as u32));
                }
                v
            }
            0x0040..=0x007f => be::<N>(&self.mem.cs1, (a - CS1_BASE) as usize),
            0x0080..=0x00bf => be::<N>(&self.mem.sram, ((a - SRAM_BASE) as usize) & (SRAM_SIZE - 1)),
            0x00d0..=0x00ef => be::<N>(self.program, (a - PROGRAM_BASE) as usize),
            0x0100..=0x013f => be::<N>(&self.mem.dram, (a - DRAM_BASE) as usize),
            0xffff if a >= ONCHIP_RAM_BASE => be::<N>(&self.mem.onchip, (a - ONCHIP_RAM_BASE) as usize),
            _ => u32::MAX >> (32 - 8 * N as u32),
        }
    }

    #[inline(always)]
    fn write_n<const N: usize>(&mut self, a: u32, v: u32) {
        match a >> 16 {
            0x0020..=0x002f => {
                let xp = &mut self.xp[((a - XP_BASE) / XP_WINDOW) as usize];
                let lo = (a & 0x3fff) as u16;
                if N == 1 {
                    xp.host_write8(lo, v as u8);
                    return;
                }
                let mut i = 0;
                while i < N {
                    xp.host_write(lo.wrapping_add(i as u16) & 0x3fff, (v >> (8 * (N - 2 - i))) as u16);
                    i += 2;
                }
            }
            0x006c if a & 0xffff < GA_SIZE => {
                for i in 0..N {
                    self.ga.write(a + i as u32, (v >> (8 * (N - 1 - i))) as u8);
                }
            }
            0x0040..=0x007f => {
                let off = (a - CS1_BASE) as usize;
                self.mem.extent[0] = self.mem.extent[0].max((off + N) as u32);
                put::<N>(&mut self.mem.cs1, off, v);
            }
            0x0080..=0x00bf => put::<N>(&mut self.mem.sram, ((a - SRAM_BASE) as usize) & (SRAM_SIZE - 1), v),
            0x0100..=0x013f => {
                let off = (a - DRAM_BASE) as usize;
                self.mem.extent[1] = self.mem.extent[1].max((off + N) as u32);
                put::<N>(&mut self.mem.dram, off, v);
            }
            0xffff if a >= ONCHIP_RAM_BASE => put::<N>(&mut self.mem.onchip, (a - ONCHIP_RAM_BASE) as usize, v),
            // 롬·그 밖: 쓰기는 버린다
            _ => {}
        }
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, a: u32) -> u8 {
        self.read_n::<1>(a) as u8
    }
    fn write8(&mut self, a: u32, v: u8) {
        self.write_n::<1>(a, u32::from(v));
    }
    fn read16(&mut self, a: u32) -> u16 {
        self.read_n::<2>(a) as u16
    }
    fn read32(&mut self, a: u32) -> u32 {
        self.read_n::<4>(a)
    }
    fn write16(&mut self, a: u32, v: u16) {
        self.write_n::<2>(a, u32::from(v));
    }
    fn write32(&mut self, a: u32, v: u32) {
        self.write_n::<4>(a, v);
    }
    fn take_pins(&mut self) -> Pins {
        let mut p = Pins::NONE;
        let (pulse, change) = self.ga.take_change();
        if pulse {
            p.irq_pulse |= 1 << IRQ_GATE_ARRAY;
        }
        p.irq[IRQ_GATE_ARRAY] = change;
        p.irq[IRQ_XP0 as usize] = self.xp[0].take_irq_change();
        p.irq[IRQ_XP1 as usize] = self.xp[1].take_irq_change();
        p
    }
    fn serial_tx(&mut self, ch: u8, byte: u8, _mpb: bool, _at: u64) {
        if ch == 0 {
            self.midi_out.push(byte);
        }
    }
}

/// 보드 칸들을 빌려 [`Bus`] 를 만든다 (`machine` 은 빌리지 않는다)
macro_rules! bus {
    ($s:expr, $roms:expr) => {
        Bus {
            ga: &mut $s.ga,
            mem: &mut $s.mem,
            xp: &mut $s.xp,
            midi_out: &mut $s.midi_out,
            cpu_rom: $roms.cpu,
            program: $roms.program,
            waves: $roms.waves(),
        }
    };
}

/// 보드가 CPU 밖에서 바꾼 IRQ 선을 CPU 에 전한다
fn flush_pins(machine: &mut Machine, ga: &mut Ga, xp: &mut [Xp; 2]) {
    let (pulse, change) = ga.take_change();
    if pulse {
        machine.set_irq_pin(IRQ_GATE_ARRAY as u8, false);
        machine.set_irq_pin(IRQ_GATE_ARRAY as u8, true);
    }
    if let Some(l) = change {
        machine.set_irq_pin(IRQ_GATE_ARRAY as u8, l);
    }
    if let Some(l) = xp[0].take_irq_change() {
        machine.set_irq_pin(IRQ_XP0, l);
    }
    if let Some(l) = xp[1].take_irq_change() {
        machine.set_irq_pin(IRQ_XP1, l);
    }
}

/// DMAC 채널 0 이 외부 요청 방식(RS 0·2·3)으로 게이트 어레이의 화면 레지스터를 목적지로 하고 있나
fn lcd_dma_wanted(machine: &Machine) -> bool {
    let rs = (machine.dmac_chcr(0) >> RS_SHIFT) & 0xf;
    if !machine.dmac_enabled(0) || !(rs == 0 || rs == 2 || rs == 3) {
        return false;
    }
    let target = machine.dmac_dar(0);
    let lo = GA_BASE + u32::from(Tc160g22af::REGISTER_LCD_COMMAND);
    let hi = GA_BASE + u32::from(Tc160g22af::REGISTER_LCD_DATA);
    (lo..=hi).contains(&target)
}

// ---------------------------------------------------------------------------------------------
// 보드
// ---------------------------------------------------------------------------------------------

/// XV-3080 보드 한 장 (GM 모드로 돈다)
pub struct Xv3080 {
    /// SH7042A, MCU 모드 2 (온칩 ROM 켬)
    machine: Machine,
    xp: [Xp; 2],
    /// 두 XP 의 DSP 를 두 코어에 나눌 때 주고받는 A 줄 기록
    link: LinkBoard,
    ga: Ga,
    mem: Mem,
    midi_in: MidiIn,
    midi_out: Ring<MIDI_OUT_CAP>,
    tick_due: u64,
    sensing_due: u64,
    scan_due: u64,
    lcd_due: u64,
    cycle_target: u64,
    cycle_frac: u32,
    /// 켜는 시간표: 다음 칸 번호, 지금 기다림의 남은 표본, 공장 초기화를 넣나
    boot_index: usize,
    boot_wait: u32,
    factory_reset: bool,
    booted: bool,
    valid: bool,
}

impl Default for Xv3080 {
    fn default() -> Self {
        Self::new()
    }
}

impl Xv3080 {
    /// 빈 보드. 쓰기 전에 [`Xv3080::setup`] 을 부른다. 크므로 호출 쪽이 한 번 놓는다.
    pub const fn new() -> Self {
        Self {
            machine: Machine::new(),
            xp: [Xp::new(), Xp::new()],
            link: LinkBoard::new(),
            ga: Ga::new(),
            mem: Mem::new(),
            midi_in: MidiIn::new(),
            midi_out: Ring::new(),
            tick_due: NONE,
            sensing_due: NONE,
            scan_due: NONE,
            lcd_due: NONE,
            cycle_target: 0,
            cycle_frac: 0,
            boot_index: 0,
            boot_wait: 0,
            factory_reset: true,
            booted: false,
            valid: false,
        }
    }

    /// 버스를 짜고 전원을 켠 뒤 켜는 시간표를 건다 (시간표는 [`Xv3080::render_sample`] 이 밟는다).
    /// 롬 크기가 틀리면 `false`. `factory_reset` 이면 GM 키 전에 펌웨어의 공장 초기화를 돌린다 (전지 SRAM 이 비어 있을 때 맞는 길, 원본 기본값).
    pub fn setup(&mut self, roms: &BoardRoms<'_>, factory_reset: bool) -> bool {
        if roms.cpu.len() != CPU_ROM_SIZE || roms.program.len() != PROGRAM_ROM_SIZE || roms.wave.len() != WAVE_SIZE {
            return false;
        }
        let m = &mut self.machine;
        m.init(ChipModel::Sh7042, 2);
        m.map_device(XP_BASE, 2 * XP_WINDOW, CLS_CS0);
        m.set_noexec(XP_BASE, 2 * XP_WINDOW, true);
        m.map_memory(CS1_BASE, CS1_SIZE, CLS_CS1);
        m.map_device(GA_BASE, GA_SIZE, CLS_CS1);
        m.set_noexec(GA_BASE, GA_SIZE, true);
        // 전지 SRAM 512 KiB 는 00C00000 까지 되풀이된다 (주소는 호스트가 접는다)
        m.map_memory(SRAM_BASE, SRAM_SPAN, CLS_CS2);
        m.map_memory(PROGRAM_BASE, PROGRAM_ROM_SIZE as u32, CLS_CS3);
        m.map_memory(DRAM_BASE, DRAM_SIZE, CLS_DRAM);
        m.invalidate_all();
        for xp in self.xp.iter_mut() {
            xp.map_wave_rom(0, PhysicalWaveRomWidth::Bits16, 0, 0);
            xp.map_wave_rom(1, PhysicalWaveRomWidth::Bits16, 0, 0);
        }
        self.mem = Mem::new();
        self.factory_reset = factory_reset;
        self.valid = true;
        self.reset(roms);
        true
    }

    /// 전원을 다시 넣고 켜는 시간표를 처음부터 (램은 그대로 — 원본 `reset` 도 램을 지우지 않는다)
    pub fn reset(&mut self, roms: &BoardRoms<'_>) {
        if !self.valid {
            return;
        }
        {
            let mut bus = bus!(self, roms);
            self.machine.reset(&mut bus);
            for ch in 0..4 {
                self.machine.set_adc_unit_input(&mut bus, 0, ch, ADC_BATTERY);
                self.machine.set_adc_unit_input(&mut bus, 1, ch, ADC_BATTERY);
            }
        }
        self.machine.set_ports7042_input(Port7042::E, PORT_E_INPUT);
        self.ga.reset();
        for xp in self.xp.iter_mut() {
            xp.reset();
        }
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);
        self.midi_in.clear();
        self.midi_out.clear();
        // CPU 의 상태 계수기는 리셋해도 줄지 않는다: 표본 걸음을 거기에 다시 맞춘다
        self.cycle_target = self.machine.now();
        self.cycle_frac = 0;
        self.tick_due = self.cycle_target + TICK_STATES;
        self.sensing_due = self.cycle_target + ACTIVE_SENSING_STATES;
        self.scan_due = self.cycle_target + PANEL_SCAN_STATES;
        self.lcd_due = NONE;
        self.boot_index = 0;
        self.boot_wait = 0;
        self.booted = false;
    }

    // ---- 입출력 ------------------------------------------------------------------------

    /// 보드가 쓸 수 있는 상태인가 (`setup` 이 성공했나)
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// 켜는 시간표(GM 키)가 끝났나. 그 전에 들어온 MIDI 는 기다린다.
    pub fn booted(&self) -> bool {
        self.booted
    }

    /// CPU 가 지금까지 쓴 상태 수 (리셋해도 줄지 않는다)
    pub fn cycles(&self) -> u64 {
        self.machine.now()
    }

    /// CPU (진단용 읽기)
    pub fn machine(&self) -> &Machine {
        &self.machine
    }

    /// CPU 가 보는 주소의 긴낱말 (진단용; 장치 창을 읽으면 그 장치가 반응하므로 메모리에만 쓴다)
    pub fn debug_read32(&mut self, roms: &BoardRoms<'_>, addr: u32) -> u32 {
        let mut bus = bus!(self, roms);
        self.machine.bus_read32(&mut bus, addr)
    }

    /// 앞면 글자 LCD (읽기 전용 — 소리와 무관)
    pub fn lcd(&self) -> &Lcd {
        &self.ga.lcd
    }

    /// 지금 소리 내는 목소리 수 (두 XP 합, 읽기 전용)
    pub fn active_voices(&self) -> u8 {
        self.xp[0].active_voices().saturating_add(self.xp[1].active_voices())
    }

    /// 펌웨어가 바깥 램에 쓴 가장 높은 곳 + 1 (CS1, DRAM; 들고 있지 않은 곳에 쓴 것도 센다) — 시험용
    pub fn ram_extent(&self) -> [u32; 2] {
        self.mem.extent
    }

    /// 전지 SRAM 512 KiB (사용자 메모리·설정; 저장하려면 이것을 꺼낸다)
    pub fn battery_sram(&self) -> &[u8] {
        &self.mem.sram
    }

    /// 전지 SRAM 을 되돌린다 (`setup` 뒤, 크기가 512 KiB 가 아니면 무시). 다음 [`Xv3080::reset`] 부터 펌웨어가 본다.
    pub fn load_battery_sram(&mut self, data: &[u8]) {
        if data.len() == SRAM_SIZE {
            self.mem.sram.copy_from_slice(data);
        }
    }

    /// MIDI IN 으로 바이트 하나 (완성된 메시지가 줄에 올라 31.25 kbaud 빠르기로 SCI0 에 들어간다)
    pub fn midi_in(&mut self, b: u8) {
        if self.valid {
            self.midi_in.push(b);
        }
    }

    /// 아직 SCI0 에 들어가지 않은 MIDI 입력 양 (원본 `midiInBacklog`)
    pub fn midi_in_backlog(&self) -> usize {
        self.midi_in.backlog()
    }

    /// 줄이 가득 차 통째로 버린 MIDI 메시지 수
    pub fn midi_in_dropped(&self) -> u32 {
        self.midi_in.dropped()
    }

    /// MIDI OUT 으로 나간 바이트 하나
    pub fn pop_midi_out(&mut self) -> Option<u8> {
        self.midi_out.pop()
    }

    /// 앞면 키 하나 (`code` = 행 * 8 + 열, [`key`]). 줄에 넣으면 앞면 훑기(120 Hz)가 하나씩 낸다
    pub fn set_key(&mut self, code: u8, pressed: bool) {
        self.ga.push_key(if pressed { code | 0x80 } else { code & 0x7f });
    }

    // ---- 표본 ---------------------------------------------------------------------------

    /// 켜는 시간표를 이번 표본 앞까지 밟는다
    fn advance_boot(&mut self) {
        while !self.booted && self.boot_wait == 0 {
            match boot_step(self.factory_reset, self.boot_index) {
                Some(Step::Wait(n)) => self.boot_wait = n,
                Some(Step::Key(k)) => self.ga.push_key(k),
                None => {
                    self.booted = true;
                    // 켜는 동안 나간 것은 곡과 상관없다
                    self.midi_out.clear();
                }
            }
            self.boot_index += 1;
        }
    }

    /// CPU 를 이번 표본 끝까지 돌린다 (사건 시각에서 끊는다)
    fn run_cpu(&mut self, roms: &BoardRoms<'_>) {
        self.advance_boot();
        if self.booted {
            let mut bus = bus!(self, roms);
            let machine = &mut self.machine;
            self.midi_in.process_sample(&mut |b| machine.sci_receive_byte(&mut bus, 0, b, false, false, false));
        }
        if self.lcd_due == NONE && lcd_dma_wanted(&self.machine) {
            self.lcd_due = self.machine.now() + 1;
        }
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);

        // 표본 하나 = CPU 상태 1031.25 개 (나머지는 넘겨 쌓는다)
        self.cycle_target += u64::from(CPU_CLOCK_HZ / SAMPLE_RATE);
        self.cycle_frac += CPU_CLOCK_HZ % SAMPLE_RATE;
        if self.cycle_frac >= SAMPLE_RATE {
            self.cycle_frac -= SAMPLE_RATE;
            self.cycle_target += 1;
        }
        let target = self.cycle_target;
        let mut bus = bus!(self, roms);
        let machine = &mut self.machine;
        let (tick, sensing, scan, lcd) = (&mut self.tick_due, &mut self.sensing_due, &mut self.scan_due, &mut self.lcd_due);
        loop {
            let now = machine.now();
            if now >= target {
                break;
            }
            let due = (*tick).min(*sensing).min(*scan).min(*lcd);
            if due <= now {
                if *lcd == due {
                    *lcd = NONE;
                    if lcd_dma_wanted(machine) {
                        machine.dmac_set_dreq(0, true);
                        machine.dmac_set_dreq(0, false);
                        *lcd = due + LCD_DMA_BYTE_STATES;
                    }
                } else if *tick == due {
                    bus.ga.raise(SOURCE_TICK);
                    *tick = due + TICK_STATES;
                } else if *sensing == due {
                    bus.ga.raise(SOURCE_ACTIVE_SENSING);
                    *sensing = due + ACTIVE_SENSING_STATES;
                } else {
                    bus.ga.deliver_key();
                    *scan = due + PANEL_SCAN_STATES;
                }
                flush_pins(machine, bus.ga, bus.xp);
                continue;
            }
            machine.run(&mut bus, target.min(due) - now);
        }
    }

    /// XP 뒤처리: IRQ 선, 기다림 한 칸, 출력 (XP0 이 DAC 직렬기를 가진다)
    fn finish_sample(&mut self) -> (i32, i32) {
        flush_pins(&mut self.machine, &mut self.ga, &mut self.xp);
        if self.boot_wait > 0 {
            self.boot_wait -= 1;
        }
        let dsp = &self.xp[0].dsp;
        if dsp.serial_output_count(SerialBus::B) >= 2 {
            let out = dsp.serial_output(SerialBus::B);
            (out[0], out[1])
        } else {
            (0, 0)
        }
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 부호 있는 24비트 값). 롬은 호출마다 빌려 준다.
    pub fn render_sample(&mut self, roms: &BoardRoms<'_>) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.run_cpu(roms);
        let w = roms.waves();
        let [x0, x1] = &mut self.xp;
        Xp::step_linked(x0, x1, &w, &w);
        self.finish_sample()
    }

    /// [`Xv3080::render_sample`] 과 같되 두 XP 의 일을 `par` 로 나란히 한다 (소리는 비트까지 같다):
    /// XP0 의 목소리 준비·DSP 는 도우미에서, XP1 의 것은 이 코어에서 (표본마다 한 번 건네고, 칸마다 주고받는 낱말만 서로 기다림 — `Xp::step_linked_par`).
    /// 도우미가 없으면 혼자 차례로 한다.
    pub fn render_sample_par(&mut self, roms: &BoardRoms<'_>, par: &dyn ParRun) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.run_cpu(roms);
        let w = roms.waves();
        let [x0, x1] = &mut self.xp;
        if !Xp::step_linked_par(x0, x1, &w, &w, &self.link, par) {
            Xp::step_linked(x0, x1, &w, &w);
        }
        self.finish_sample()
    }
}

impl core::fmt::Debug for Xv3080 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Xv3080").field("valid", &self.valid).field("booted", &self.booted).finish_non_exhaustive()
    }
}


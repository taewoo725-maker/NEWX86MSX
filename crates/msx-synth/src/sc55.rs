// made in Kim.T.W. 수정일 : 2026-12-16
//! Nuked-SC55 — Roland SC-55 / SC-55mkII 실기 롬 에뮬레이션 (H8/532 MCU + PCM 칩 + 서브 MCU + LCD).
//!
//! 정답지 = 9.0.23 `third_party/nukedsc55/`(nukeykt, GPL-2.0-or-later, 2026-09-12 판 cc801b2 를 C 로 옮긴 것)의
//! `mcu.c`·`mcu_opcodes.c`·`mcu_interrupt.c`·`mcu_timer.c`·`submcu.c`·`pcm.c`·`lcd.c` 와 감싸개 `sc55w.c`.
//! 줄 단위로 옮겼다: 한 MCU 명령씩(`mcu_step` = 원본 `MCU_Step`), 정수 폭·부호·잘림은 C 와 같게, 표는 스크립트로 만든다
//! (`sc55/font.rs`·`optab.rs`·`smtab.rs`).
//!
//! 쓰는 법 (롬은 저장소에 없다 — 사용자가 가져온다):
//! ```ignore
//! let mut sc = Box::new(Sc55::new());                  // 약 4.7 MiB — 큰 덩어리(힙)에 둔다
//! for idx in 0..5 { sc.load(Sc55Model::Mk2, idx, &file_bytes[idx]); }   // SC55_FILES[model][idx] 이름의 파일 내용
//! sc.start(Sc55Model::Mk2);
//! sc.reset();                                          // GS 리셋 SysEx (처리에 1 초 넘게 걸림)
//! sc.midi(0x90); sc.midi(60); sc.midi(100);            // MIDI 바이트
//! sc.render(&mut left, &mut right);                    // 48 kHz 스테레오 (±32767)
//! ```
//! 한 스레드: `render` 가 필요한 만큼 MCU 를 돌린다 (원본의 작업 스레드 없음). 상태는 전부 이 구조체 안에 있다
//! (전역 없음). 롬 영상(rom1 32 KiB, rom2 256/512 KiB, 웨이브 롬 풂 2+1+1 MiB, 서브 MCU 롬 4 KiB)도 구조체 안.
//!
//! 변종: SC-155·SC-55ST·SC-B55·SCC-1A 는 [`Sc55Variant`] 와 `load_variant`/`start_variant` 로 켠다 (원본 `mcu_sc155`·`mcu_st`·`mcu_scb55`·`mcu_cm300`).
//! 이식하지 않은 것: JV-880 갈래(원본 `mcu_jv880` 은 이 감싸개에서 늘 0),
//! SDL 키보드 입력(단추는 [`Sc55::set_buttons`] 로 대신 넣음 — 안 누르면 `mcu_button_pressed` 가 0 이라 원본과 같음), 돌리개, 화면 그리기(SDL), 작업 스레드, printf.

// 원본 C 와 줄 단위로 맞춰 둔 꼴(늦은 초기화·같은 가지·0 과의 연산 등)을 clippy 가 다듬으라고 하지만 일부러 그대로 둔다.
#![allow(
    clippy::too_many_lines,
    clippy::needless_late_init,
    clippy::identity_op,
    clippy::if_same_then_else,
    clippy::collapsible_match,
    clippy::manual_range_patterns,
    clippy::needless_range_loop
)]

mod font;
mod ops;
mod optab;
mod pcm;
pub mod romid;
mod sm;
mod smtab;

use font::LCD_FONT;

/// 롬 세트 (원본 `ROM_SET_MK2` / `ROM_SET_MK1`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sc55Model {
    /// SC-55mkII: rom1.bin rom2.bin waverom1.bin waverom2.bin rom_sm.bin (66207 Hz)
    Mk2 = 0,
    /// SC-55: sc55_rom1.bin sc55_rom2.bin sc55_waverom1.bin sc55_waverom2.bin sc55_waverom3.bin (64000 Hz)
    Mk1 = 1,
}

/// 파일 개수 (`SC55_NFILE`).
pub const SC55_NFILE: usize = 5;

/// 롬 파일 이름 (`sc55w_files`) — `load` 의 `idx` 순서.
pub const SC55_FILES: [[&str; SC55_NFILE]; 2] = [
    ["rom1.bin", "rom2.bin", "waverom1.bin", "waverom2.bin", "rom_sm.bin"],
    ["sc55_rom1.bin", "sc55_rom2.bin", "sc55_waverom1.bin", "sc55_waverom2.bin", "sc55_waverom3.bin"],
];

/// SC-55 계열 기종. 롬 묶음은 [`Sc55Model`] 둘뿐이지만, 같은 칩에 롬·배선만 다른 변종이 있다 (gearmulator `getSc55DeviceProfile` 표).
/// `load_variant`·`start_variant` 에 넘긴다. 첫 값(0)이 `Sc55::new()` 의 처음 상태(= SC-55mkII)라 0 으로 채워도 유효하다.
///
/// 파일 칸 (`idx`) 은 모두 같은 뜻이다: 0 = 내부 롬(32 KiB, H8/532 안의 롬), 1 = 프로그램 롬(256 또는 512 KiB),
/// 2·3·4 = 웨이브 롬 (원판 계열 1 MiB 세 장 / mkII 계열 2 MiB + 1 MiB 와 4 KiB 서브 MCU 롬 `rom_sm.bin`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u8)]
pub enum Sc55Variant {
    /// SC-55mkII (mkII 롬 묶음, 서브 MCU 로 MIDI 를 받음)
    #[default]
    Sc55Mk2 = 0,
    /// SC-55 원판 (v1.00 ~ v2.00)
    Sc55 = 1,
    /// SC-155: SC-55 v2.00 과 같은 내부 롬 + 자기 프로그램 롬(`sc155_program`), 웨이브 롬은 SC-55 의 세 장 그대로.
    /// 슬라이더 아날로그 입력이 P9DR 로 골라진다.
    Sc155 = 2,
    /// SC-55ST: mkII 의 내부 롬·웨이브 롬·서브 MCU 롬 + 256 KiB 프로그램 롬(`sc55st_program`)
    Sc55St = 3,
    /// SC-B55 (사운드 카드): mkII 칩 + 자기 내부·프로그램 롬. 서브 MCU 가 없어 MIDI 가 H8 직렬 포트로 바로 들어가고,
    /// 두 번째 웨이브 롬(1 MiB)은 PCM 칩의 **세 번째 자리**(원판의 waverom3 자리)에 꽂힌다. 칸 4(`rom_sm`)는 쓰지 않는다.
    ScB55 = 4,
    /// SCC-1A (카드): 원판 칩 + 자기 내부·프로그램 롬(1.30) + 자기 웨이브 롬 세 장. 전면판이 없어 아날로그 입력이 전부 0.
    Scc1a = 5,
}

impl Sc55Variant {
    /// 이 변종이 쓰는 롬 묶음 (칩 세대)
    pub const fn model(self) -> Sc55Model {
        match self {
            Sc55Variant::Sc55 | Sc55Variant::Sc155 | Sc55Variant::Scc1a => Sc55Model::Mk1,
            _ => Sc55Model::Mk2,
        }
    }

    /// 화면에 보일 이름
    pub const fn name(self) -> &'static str {
        match self {
            Sc55Variant::Sc55Mk2 => "SC-55mkII",
            Sc55Variant::Sc55 => "SC-55",
            Sc55Variant::Sc155 => "SC-155",
            Sc55Variant::Sc55St => "SC-55ST",
            Sc55Variant::ScB55 => "SC-B55",
            Sc55Variant::Scc1a => "SCC-1A",
        }
    }

    /// 켜기 전에 `load_variant` 로 넣어야 하는 칸들 (비트 `1 << idx`). SC-B55 만 칸 4 가 필요 없다.
    pub const fn need_mask(self) -> u32 {
        match self {
            Sc55Variant::ScB55 => 0b01111,
            _ => 0b11111,
        }
    }

    /// 서브 MCU 없이 MIDI 가 H8 직렬 포트로 바로 들어가나 (원판 계열은 늘 그렇고, mkII 계열 중에는 SC-B55)
    const fn direct_midi(self) -> bool {
        matches!(self, Sc55Variant::ScB55)
    }
}

// ---------------------------------------------------------------------------------------------- 상수 (mcu.h)
const DEV_P9DDR: usize = 0x7e;
const DEV_P9DR: usize = 0x7f;
const DEV_P1CR: usize = 0x7c;
const DEV_RAME: usize = 0x79;
const DEV_IPRA: usize = 0x70;
const DEV_IPRB: usize = 0x71;
const DEV_IPRC: usize = 0x72;
const DEV_IPRD: usize = 0x73;
const DEV_ADDRAH: usize = 0x60;
const DEV_ADDRAL: usize = 0x61;
const DEV_ADCSR: usize = 0x68;
const DEV_SCR: usize = 0x5a;
const DEV_SSR: usize = 0x5c;
const DEV_RDR: usize = 0x5d;
const DEV_TMR_TCR: usize = 0x50;
const DEV_TMR_TCSR: usize = 0x51;
const DEV_TMR_TCORA: usize = 0x52;
const DEV_TMR_TCORB: usize = 0x53;
const DEV_TMR_TCNT: usize = 0x54;

pub(crate) const STATUS_T: u16 = 0x8000;
pub(crate) const STATUS_N: u16 = 0x08;
pub(crate) const STATUS_Z: u16 = 0x04;
pub(crate) const STATUS_V: u16 = 0x02;
pub(crate) const STATUS_C: u16 = 0x01;
pub(crate) const STATUS_INT_MASK: u16 = 0x700;
const SR_MASK: u16 = 0x870f;

const VECTOR_RESET: u32 = 0;
const VECTOR_INVALID_INSTRUCTION: u32 = 2;
const VECTOR_ADDRESS_ERROR: u32 = 8;
const VECTOR_TRACE: u32 = 9;
const VECTOR_NMI: u32 = 11;
const VECTOR_TRAPA_0: u32 = 16;
const VECTOR_IRQ0: u32 = 32;
const VECTOR_IRQ1: u32 = 33;
const VECTOR_INTERNAL_INTERRUPT_94: u32 = 37;
const VECTOR_INTERNAL_INTERRUPT_98: u32 = 38;
const VECTOR_INTERNAL_INTERRUPT_9C: u32 = 39;
const VECTOR_INTERNAL_INTERRUPT_A4: u32 = 41;
const VECTOR_INTERNAL_INTERRUPT_A8: u32 = 42;
const VECTOR_INTERNAL_INTERRUPT_AC: u32 = 43;
const VECTOR_INTERNAL_INTERRUPT_B4: u32 = 45;
const VECTOR_INTERNAL_INTERRUPT_B8: u32 = 46;
const VECTOR_INTERNAL_INTERRUPT_BC: u32 = 47;
const VECTOR_INTERNAL_INTERRUPT_C0: u32 = 48;
const VECTOR_INTERNAL_INTERRUPT_C4: u32 = 49;
const VECTOR_INTERNAL_INTERRUPT_C8: u32 = 50;
const VECTOR_INTERNAL_INTERRUPT_D4: u32 = 53;
const VECTOR_INTERNAL_INTERRUPT_D8: u32 = 54;
const VECTOR_INTERNAL_INTERRUPT_E0: u32 = 56;

// 인터럽트 원천 (mcu_interrupt.h)
const INTERRUPT_SOURCE_NMI: usize = 0;
const INTERRUPT_SOURCE_IRQ0: usize = 1;
const INTERRUPT_SOURCE_IRQ1: usize = 2;
const INTERRUPT_SOURCE_FRT0_OCIA: usize = 4;
const INTERRUPT_SOURCE_FRT0_OCIB: usize = 5;
const INTERRUPT_SOURCE_FRT0_FOVI: usize = 6;
const INTERRUPT_SOURCE_FRT1_OCIA: usize = 8;
const INTERRUPT_SOURCE_FRT1_OCIB: usize = 9;
const INTERRUPT_SOURCE_FRT1_FOVI: usize = 10;
const INTERRUPT_SOURCE_FRT2_OCIA: usize = 12;
const INTERRUPT_SOURCE_FRT2_OCIB: usize = 13;
const INTERRUPT_SOURCE_FRT2_FOVI: usize = 14;
const INTERRUPT_SOURCE_TIMER_CMIA: usize = 15;
const INTERRUPT_SOURCE_TIMER_CMIB: usize = 16;
const INTERRUPT_SOURCE_TIMER_OVI: usize = 17;
const INTERRUPT_SOURCE_ANALOG: usize = 18;
const INTERRUPT_SOURCE_UART_RX: usize = 19;
const INTERRUPT_SOURCE_UART_TX: usize = 20;
const INTERRUPT_SOURCE_MAX: usize = 21;

pub(crate) const EXCEPTION_SOURCE_ADDRESS_ERROR: u32 = 0;
pub(crate) const EXCEPTION_SOURCE_INVALID_INSTRUCTION: u32 = 1;
pub(crate) const EXCEPTION_SOURCE_TRACE: u32 = 2;

const UART_BUFFER_SIZE: u32 = 8192;
const RING: u32 = 4096;

const ANALOG_LEVEL_BATTERY: u16 = 0x2a0;
const ANALOG_LEVEL_SW_3: u16 = 0x3ff;

// ---------------------------------------------------------------------------------------------- 구조체
/// H8/532 CPU 상태 (`mcu_t`).
pub struct Mcu {
    pub r: [u16; 8],
    pub pc: u16,
    pub sr: u16,
    pub cp: u8,
    pub dp: u8,
    pub ep: u8,
    pub tp: u8,
    pub br: u8,
    pub sleep: u8,
    pub ex_ignore: u8,
    pub exception_pending: i32,
    pub interrupt_pending: [u8; INTERRUPT_SOURCE_MAX],
    pub trapa_pending: [u8; 16],
    pub cycles: u64,
}

impl Mcu {
    const fn new() -> Self {
        Mcu {
            r: [0; 8],
            pc: 0,
            sr: 0,
            cp: 0,
            dp: 0,
            ep: 0,
            tp: 0,
            br: 0,
            sleep: 0,
            ex_ignore: 0,
            exception_pending: 0,
            interrupt_pending: [0; INTERRUPT_SOURCE_MAX],
            trapa_pending: [0; 16],
            cycles: 0,
        }
    }
}

/// 자유 실행 타이머 (`frt_t`).
#[derive(Clone, Copy)]
pub struct Frt {
    pub tcr: u8,
    pub tcsr: u8,
    pub frc: u16,
    pub ocra: u16,
    pub ocrb: u16,
    pub icr: u16,
    pub status_rd: u8,
}

impl Frt {
    const fn new() -> Self {
        Frt { tcr: 0, tcsr: 0, frc: 0, ocra: 0, ocrb: 0, icr: 0, status_rd: 0 }
    }
}

/// 8비트 타이머 (`mcu_timer_t`).
#[derive(Clone, Copy)]
pub struct Tmr {
    pub tcr: u8,
    pub tcsr: u8,
    pub tcora: u8,
    pub tcorb: u8,
    pub tcnt: u8,
    pub status_rd: u8,
}

impl Tmr {
    const fn new() -> Self {
        Tmr { tcr: 0, tcsr: 0, tcora: 0, tcorb: 0, tcnt: 0, status_rd: 0 }
    }
}

/// PCM 칩 상태 (`pcm_t`).
pub struct Pcm {
    pub ram1: [[u32; 8]; 32],
    pub ram2: [[u16; 16]; 32],
    pub select_channel: u32,
    pub voice_mask: u32,
    pub voice_mask_pending: u32,
    pub voice_mask_updating: u32,
    pub write_latch: u32,
    pub wave_read_address: u32,
    pub wave_byte_latch: u8,
    pub read_latch: u32,
    pub config_reg_3c: u8,
    pub config_reg_3d: u8,
    pub irq_channel: u32,
    pub irq_assert: u32,
    pub nfs: u32,
    pub tv_counter: u32,
    pub cycles: u64,
    pub eram: [u16; 0x4000],
    pub accum_l: i32,
    pub accum_r: i32,
    pub rcsum: [i32; 2],
}

impl Pcm {
    const fn new() -> Self {
        Pcm {
            ram1: [[0; 8]; 32],
            ram2: [[0; 16]; 32],
            select_channel: 0,
            voice_mask: 0,
            voice_mask_pending: 0,
            voice_mask_updating: 0,
            write_latch: 0,
            wave_read_address: 0,
            wave_byte_latch: 0,
            read_latch: 0,
            config_reg_3c: 0,
            config_reg_3d: 0,
            irq_channel: 0,
            irq_assert: 0,
            nfs: 0,
            tv_counter: 0,
            cycles: 0,
            eram: [0; 0x4000],
            accum_l: 0,
            accum_r: 0,
            rcsum: [0; 2],
        }
    }
}

/// 서브 MCU 상태 (`submcu_t`).
pub struct SubMcu {
    pub pc: u16,
    pub a: u8,
    pub x: u8,
    pub y: u8,
    pub s: u8,
    pub sr: u8,
    pub cycles: u64,
    pub sleep: u8,
}

impl SubMcu {
    const fn new() -> Self {
        SubMcu { pc: 0, a: 0, x: 0, y: 0, s: 0, sr: 0, cycles: 0, sleep: 0 }
    }
}

/// SC-55 에뮬레이터 하나의 모든 상태. **약 4.7 MiB** (롬 영상 포함) — 힙 같은 큰 자리에 둘 것
/// (스택에 만들면 넘친다. 시험은 큰 스택 스레드에서 `Box::new`).
pub struct Sc55 {
    mcu: Mcu,
    dev_register: [u8; 0x80],
    // 롬 영상
    rom1: [u8; 0x8000],
    rom2: [u8; 0x80000],
    rom2_mask: usize,
    waverom1: [u8; 0x200000],
    waverom2: [u8; 0x100000],
    waverom3: [u8; 0x100000],
    sm_rom: [u8; 4096],
    // 기억장치
    ram: [u8; 0x400],
    sram: [u8; 0x8000],
    mk1: bool,
    // mcu.c 의 정적 변수
    ga_int: [i32; 8],
    ga_int_enable: i32,
    ga_int_trigger: i32,
    ga_lcd_counter: i32,
    io_sd: u8,
    adf_rd: i32,
    analog_end_time: u64,
    ssr_rd: i32,
    uart_write_ptr: u32,
    uart_read_ptr: u32,
    uart_buffer: [u8; UART_BUFFER_SIZE as usize],
    /// 고리가 가득 차서 버린 바이트 수 (진단, 켠 뒤 모두)
    uart_dropped: u32,
    /// 바이트를 버렸으니, 고리가 비면 다음 새 메시지 앞에서 모든 음 끄기를 보낼 차례 (버린 것 중에 노트 오프가 있었으면 음이 계속 울리므로. 2026-12-15)
    panic_due: bool,
    /// 보낸 "버림 뒤 모든 음 끄기" 횟수 (진단)
    pub uart_panics: u32,
    uart_rx_byte: u8,
    uart_rx_delay: u64,
    uart_tx_delay: u64,
    mcu_p0_data: u8,
    mcu_p1_data: u8,
    mcu_button_pressed: u32,
    // 일반 피연산자 상태 (mcu_opcodes.c 의 전역)
    op_type: u32,
    op_ea: u16,
    op_ep: u8,
    op_size: u8,
    op_reg: u8,
    op_status: u8,
    op_data: u16,
    opcode_extended: u8,
    // 타이머 (mcu_timer.c)
    frt: [Frt; 3],
    timer: Tmr,
    timer_cycles: u64,
    /// 타이머별로 여기까지 돌렸음 (`TIMER_AdvanceOne`: 게으르게 — 사건이 닿거나 레지스터를 만질 때만 `timer_cycles` 까지 따라잡음)
    tpos: [u64; 4],
    /// 타이머별 다음 사건 틱 (없으면 `u64::MAX`) 과 그 최솟값
    tnext: [u64; 4],
    next_event: u64,
    timer_tempreg: u8,
    // LCD (lcd.c)
    lcd_dl: u32,
    lcd_n: u32,
    lcd_f: u32,
    lcd_d: u32,
    lcd_c: u32,
    lcd_b: u32,
    lcd_id: u32,
    lcd_s: u32,
    lcd_dd_ram: u32,
    lcd_ac: u32,
    lcd_cg_ram: u32,
    lcd_ram_mode: u32,
    lcd_data: [u8; 80],
    lcd_cg: [u8; 64],
    lcd_enable: u8,
    // PCM·서브 MCU
    pcm: Pcm,
    sm: SubMcu,
    sm_ram: [u8; 128],
    sm_shared_ram: [u8; 192],
    sm_access: [u8; 0x18],
    sm_p0_dir: u8,
    sm_p1_dir: u8,
    sm_device_mode: [u8; 32],
    sm_cts: u8,
    sm_timer_cycles: u64,
    sm_timer_prescaler: u8,
    sm_timer_counter: u8,
    sm_uart_rx_gotbyte: u8,
    sm_uart_rx_byte: u8,
    sm_uart_rx_delay: u64,
    // 감싸개 (sc55w.c)
    ready: bool,
    model: Sc55Model,
    variant: Sc55Variant,
    have: u32,
    steps: u32,
    ring: [[i16; 2]; RING as usize],
    rw: u32,
    rr: u32,
    prev: [i16; 2],
    cur: [i16; 2],
    frac: u32,
    step: u32,
    /// 48 kHz 변환기 (2026-12-12 선형 보간 → 거르는 변환, [`crate::resample`]). 0 으로 채운 자리가 그대로 빈 변환기다
    rs: crate::resample::Resampler,
}

// 상태가 수 MiB 라 `{:?}` 로 찍지 않는다 (`Msx` 의 Debug 가 이 칸을 지나가게만)
impl core::fmt::Debug for Sc55 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Sc55")
    }
}

impl Default for Sc55 {
    fn default() -> Self {
        Self::new()
    }
}

/// 전면 단추 번호 (원본 `mcu.h` 의 `MCU_BUTTON_*`: 비트 위치. SC-55·mkII 공통). `set_buttons` 의 마스크는 `1 << 번호` 를 합친 것.
pub mod button {
    pub const POWER: u32 = 0;
    pub const INST_L: u32 = 3;
    pub const INST_R: u32 = 4;
    pub const INST_MUTE: u32 = 5;
    pub const INST_ALL: u32 = 6;
    pub const MIDI_CH_L: u32 = 8;
    pub const MIDI_CH_R: u32 = 9;
    pub const CHORUS_L: u32 = 10;
    pub const CHORUS_R: u32 = 11;
    pub const PAN_L: u32 = 12;
    pub const PAN_R: u32 = 13;
    pub const PART_R: u32 = 14;
    pub const KEY_SHIFT_L: u32 = 16;
    pub const KEY_SHIFT_R: u32 = 17;
    pub const REVERB_L: u32 = 18;
    pub const REVERB_R: u32 = 19;
    pub const LEVEL_L: u32 = 20;
    pub const LEVEL_R: u32 = 21;
    pub const PART_L: u32 = 22;
}

impl Sc55 {
    /// 지금 눌려 있는 전면 단추들 (`1 << button::*` 의 합, 누르는 동안 1·떼면 0 — 원본 `mcu_button_pressed`). 0 이면 원본과 똑같이 돈다.
    pub fn set_buttons(&mut self, mask: u32) {
        self.mcu_button_pressed = mask;
    }

    /// 이미 **0 바이트로 채워진** `Sc55` 를 `new()` 와 같은 상태로 맞춘다 — 스택에 4.7 MiB 를 올리지 않으려는 껍데기용 (UEFI 스택은 4~8 MiB):
    /// 껍데기가 0 으로 채운 자리를 `&mut Sc55` 로 보고(그 `unsafe` 는 껍데기 몫 — 0 비트 패턴은 모든 필드에 유효) 이것만 부른다.
    /// `new()` 에서 0 이 아닌 값은 `rom2_mask`·`lcd_enable` 뿐이다(시험 `init_zeroed_equals_new` 가 바이트까지 지킨다).
    pub fn init_zeroed(&mut self) {
        self.rom2_mask = 0x80000 - 1;
        self.lcd_enable = 1;
    }

    /// 빈 상태 (롬 없음, 꺼짐). 구조체가 크다 — 값으로 넘기지 말고 바로 `Box` 등에 둘 것.
    pub const fn new() -> Self {
        Sc55 {
            mcu: Mcu::new(),
            dev_register: [0; 0x80],
            rom1: [0; 0x8000],
            rom2: [0; 0x80000],
            rom2_mask: 0x80000 - 1,
            waverom1: [0; 0x200000],
            waverom2: [0; 0x100000],
            waverom3: [0; 0x100000],
            sm_rom: [0; 4096],
            ram: [0; 0x400],
            sram: [0; 0x8000],
            mk1: false,
            ga_int: [0; 8],
            ga_int_enable: 0,
            ga_int_trigger: 0,
            ga_lcd_counter: 0,
            io_sd: 0,
            adf_rd: 0,
            analog_end_time: 0,
            ssr_rd: 0,
            uart_write_ptr: 0,
            uart_read_ptr: 0,
            uart_buffer: [0; UART_BUFFER_SIZE as usize],
            uart_dropped: 0,
            panic_due: false,
            uart_panics: 0,
            uart_rx_byte: 0,
            uart_rx_delay: 0,
            uart_tx_delay: 0,
            mcu_p0_data: 0,
            mcu_p1_data: 0,
            mcu_button_pressed: 0,
            op_type: 0,
            op_ea: 0,
            op_ep: 0,
            op_size: 0,
            op_reg: 0,
            op_status: 0,
            op_data: 0,
            opcode_extended: 0,
            frt: [Frt::new(); 3],
            timer: Tmr::new(),
            timer_cycles: 0,
            tpos: [0; 4],
            tnext: [0; 4],
            next_event: 0,
            timer_tempreg: 0,
            lcd_dl: 0,
            lcd_n: 0,
            lcd_f: 0,
            lcd_d: 0,
            lcd_c: 0,
            lcd_b: 0,
            lcd_id: 0,
            lcd_s: 0,
            lcd_dd_ram: 0,
            lcd_ac: 0,
            lcd_cg_ram: 0,
            lcd_ram_mode: 0,
            lcd_data: [0; 80],
            lcd_cg: [0; 64],
            lcd_enable: 1,
            pcm: Pcm::new(),
            sm: SubMcu::new(),
            sm_ram: [0; 128],
            sm_shared_ram: [0; 192],
            sm_access: [0; 0x18],
            sm_p0_dir: 0,
            sm_p1_dir: 0,
            sm_device_mode: [0; 32],
            sm_cts: 0,
            sm_timer_cycles: 0,
            sm_timer_prescaler: 0,
            sm_timer_counter: 0,
            sm_uart_rx_gotbyte: 0,
            sm_uart_rx_byte: 0,
            sm_uart_rx_delay: 0,
            ready: false,
            model: Sc55Model::Mk2,
            variant: Sc55Variant::Sc55Mk2,
            have: 0,
            steps: 0,
            ring: [[0; 2]; RING as usize],
            rw: 0,
            rr: 0,
            prev: [0; 2],
            cur: [0; 2],
            frac: 0,
            step: 0,
            rs: crate::resample::Resampler::new(),
        }
    }

    // ------------------------------------------------------------------------------------------ 감싸개 (sc55w.c)
    /// `idx` 번째 롬 파일(`SC55_FILES[model][idx]`)의 내용을 넣는다 (웨이브 롬은 여기서 풂 = `unscramble`). 크기가 틀리면 false.
    /// 모델별 크기: rom1 32 KiB, rom2 256 또는 512 KiB, waverom1 (MK1 1 MiB / MK2 2 MiB), waverom2 1 MiB,
    /// 다섯째 (MK1 waverom3 1 MiB / MK2 rom_sm 4 KiB).
    pub fn load(&mut self, model: Sc55Model, idx: usize, data: &[u8]) -> bool {
        let n = data.len();
        let mk1 = model == Sc55Model::Mk1;
        if idx >= SC55_NFILE {
            return false;
        }
        match idx {
            0 => {
                if n != 0x8000 {
                    return false;
                }
                self.rom1.copy_from_slice(data);
            }
            1 => {
                if n != 0x80000 && n != 0x40000 {
                    return false;
                }
                self.rom2[..n].copy_from_slice(data);
                self.rom2_mask = n - 1;
            }
            2 => {
                if n != if mk1 { 0x100000 } else { 0x200000 } {
                    return false;
                }
                unscramble(data, &mut self.waverom1, n);
            }
            3 => {
                if n != 0x100000 {
                    return false;
                }
                unscramble(data, &mut self.waverom2, n);
            }
            _ => {
                if mk1 {
                    if n != 0x100000 {
                        return false;
                    }
                    unscramble(data, &mut self.waverom3, n);
                } else {
                    if n != 0x1000 {
                        return false;
                    }
                    self.sm_rom.copy_from_slice(data);
                }
            }
        }
        self.have |= 1 << idx;
        true
    }

    /// 변종(`Sc55Variant`)의 `idx` 번째 파일을 넣는다 (칸 뜻은 `Sc55Variant` 설명). 크기가 틀리면 false.
    /// 변종마다 달라지는 것: SC-B55 의 칸 3(두 번째 웨이브 롬)은 PCM 칩 세 번째 자리(`waverom3`)에 넣고 칸 4 는 받지 않는다.
    pub fn load_variant(&mut self, variant: Sc55Variant, idx: usize, data: &[u8]) -> bool {
        if variant == Sc55Variant::ScB55 {
            match idx {
                3 => {
                    if data.len() != 0x100000 {
                        return false;
                    }
                    unscramble(data, &mut self.waverom3, data.len());
                    self.have |= 1 << 3;
                    return true;
                }
                4.. => return false,
                _ => {}
            }
        }
        self.load(variant.model(), idx, data)
    }

    /// 변종으로 켠다 (`load_variant` 로 필요한 칸을 다 넣은 뒤). 모자라면 false. 그 밖은 [`Sc55::start`] 와 같다.
    pub fn start_variant(&mut self, variant: Sc55Variant) -> bool {
        self.start_inner(variant)
    }

    /// 파일 다 넣은 뒤 켬 (`sc55w_start`). 롬이 모자라면 false. 롬을 뺀 모든 상태를 처음으로 되돌린다.
    pub fn start(&mut self, model: Sc55Model) -> bool {
        self.start_inner(match model {
            Sc55Model::Mk2 => Sc55Variant::Sc55Mk2,
            Sc55Model::Mk1 => Sc55Variant::Sc55,
        })
    }

    /// 지금 켜 둔 변종
    pub fn variant(&self) -> Sc55Variant {
        self.variant
    }

    fn start_inner(&mut self, variant: Sc55Variant) -> bool {
        let model = variant.model();
        self.ready = false;
        let need = variant.need_mask();
        if self.have & need != need {
            return false;
        }
        self.model = model;
        self.variant = variant;
        self.power_on(false);
        true
    }

    /// 전원 넣기: 롬(과 `keep_sram` 이면 배터리 램)만 남기고 처음 상태로. `start_inner` 와 `factory_reset` 이 같이 쓴다.
    fn power_on(&mut self, keep_sram: bool) {
        let model = self.variant.model();
        self.clear_state(keep_sram);
        self.mk1 = model == Sc55Model::Mk1;
        // MCU_Init(); MCU_PatchROM() (빈 함수); MCU_Reset(); SM_Reset(); PCM_Reset(); TIMER_Reset();
        self.mcu_reset();
        self.sm_reset();
        self.pcm = Pcm::new();
        self.timer_reset();
        self.rw = 0;
        self.rr = 0;
        self.frac = 0;
        self.prev = [0; 2];
        self.cur = [0; 2];
        let hz = if model == Sc55Model::Mk1 { 64000u32 } else { 66207u32 };
        self.step = ((u64::from(hz) << 16) / 48000) as u32;
        self.rs.design(hz);
        self.steps = 0;
        self.ready = true;
    }

    /// 공장 초기화 (원본 gearmulator `Sc55Board::runFactoryReset`): 전면 단추 INSTRUMENT 왼쪽+오른쪽을 켠 채 약 8 초,
    /// 뗐다가 ALL 을 눌러 "Init All" 을 끝낸 뒤, 배터리 램은 남기고 전원을 다시 넣는다.
    /// 처음 켠 SC-155 는 램이 비어 있어 파트 설정이 엉망(악기 번호·프로그램 체인지가 안 먹음)이라, 켠 직후 한 번 불러야 한다.
    /// 에뮬 시간 약 10 초를 돌리므로 렌더 코어에서 부를 것. 켜져 있지 않거나 전면판이 없는 변종이면 false.
    pub fn factory_reset(&mut self) -> bool {
        if !self.ready || matches!(self.variant, Sc55Variant::Scc1a | Sc55Variant::Sc55St | Sc55Variant::ScB55) {
            return false;
        }
        let both = (1u32 << button::INST_L) | (1u32 << button::INST_R);
        let all = 1u32 << button::INST_ALL;
        self.run_samples(8 * 48000, both);
        self.run_samples(48000 / 4, 0);
        self.run_samples(48000 / 10, all);
        self.run_samples(2 * 48000, 0);
        self.mcu_button_pressed = 0;
        self.power_on(true);
        self.ready
    }

    /// 공장 초기화를 조금씩 나눠 돌린다 (`factory_reset` 과 같은 순서). `pos` 는 지금까지 돌린 표본 수(처음엔 0)이고,
    /// 이번에 최대 `budget` 표본만 돌린다. 모두 끝나 전원을 다시 넣었으면 true. 켜져 있지 않거나 전면판이 없는 변종이면 바로 true.
    /// MSX 가 멈추지 않게 호출 쪽이 시간을 나눠 부른다.
    pub fn factory_reset_step(&mut self, pos: &mut u32, budget: u32) -> bool {
        if !self.ready || matches!(self.variant, Sc55Variant::Scc1a | Sc55Variant::Sc55St | Sc55Variant::ScB55) {
            return true;
        }
        let both = (1u32 << button::INST_L) | (1u32 << button::INST_R);
        let all = 1u32 << button::INST_ALL;
        // (길이, 누른 단추): 약 8 초 · 0.25 초 · 0.1 초 · 2 초
        const PHASES: [(u32, u32); 4] = [(8 * 48000, 0), (48000 / 4, 1), (48000 / 10, 2), (2 * 48000, 1)];
        let total: u32 = PHASES.iter().map(|p| p.0).sum();
        let mut left = budget;
        while left > 0 && *pos < total && self.ready {
            let (mut start, mut k) = (0u32, 0usize);
            while k < PHASES.len() - 1 && *pos >= start + PHASES[k].0 {
                start += PHASES[k].0;
                k += 1;
            }
            let n = left.min(start + PHASES[k].0 - *pos);
            let b = match k {
                0 => both,
                2 => all,
                _ => 0,
            };
            self.run_samples(n, b);
            *pos += n;
            left -= n;
        }
        if *pos >= total {
            self.mcu_button_pressed = 0;
            self.power_on(true);
            return true;
        }
        false
    }

    /// 단추를 `buttons` 로 둔 채 48 kHz 표본 `n` 개만큼 돌린다 (소리는 버린다).
    fn run_samples(&mut self, mut n: u32, buttons: u32) {
        self.mcu_button_pressed = buttons;
        let (mut l, mut r) = ([0i32; 256], [0i32; 256]);
        while n > 0 && self.ready {
            let k = n.min(256) as usize;
            self.render(&mut l[..k], &mut r[..k]);
            n -= k as u32;
        }
    }

    /// 롬 빼고 전부 0 (새 프로세스에서 시작한 C 와 같은 처음 상태). `keep_sram` 이면 배터리 램은 남긴다.
    fn clear_state(&mut self, keep_sram: bool) {
        self.mcu = Mcu::new();
        self.dev_register = [0; 0x80];
        self.ram = [0; 0x400];
        if !keep_sram {
            self.sram = [0; 0x8000];
        }
        self.ga_int = [0; 8];
        self.ga_int_enable = 0;
        self.ga_int_trigger = 0;
        self.ga_lcd_counter = 0;
        self.io_sd = 0;
        self.adf_rd = 0;
        self.analog_end_time = 0;
        self.ssr_rd = 0;
        self.uart_write_ptr = 0;
        self.uart_read_ptr = 0;
        self.uart_buffer = [0; UART_BUFFER_SIZE as usize];
        self.uart_rx_byte = 0;
        self.uart_rx_delay = 0;
        self.uart_tx_delay = 0;
        self.mcu_p0_data = 0;
        self.mcu_p1_data = 0;
        self.mcu_button_pressed = 0;
        self.op_type = 0;
        self.op_ea = 0;
        self.op_ep = 0;
        self.op_size = 0;
        self.op_reg = 0;
        self.op_status = 0;
        self.op_data = 0;
        self.opcode_extended = 0;
        self.lcd_dl = 0;
        self.lcd_n = 0;
        self.lcd_f = 0;
        self.lcd_d = 0;
        self.lcd_c = 0;
        self.lcd_b = 0;
        self.lcd_id = 0;
        self.lcd_s = 0;
        self.lcd_dd_ram = 0;
        self.lcd_ac = 0;
        self.lcd_cg_ram = 0;
        self.lcd_ram_mode = 0;
        self.lcd_data = [0; 80];
        self.lcd_cg = [0; 64];
        self.lcd_enable = 1;
        self.sm_ram = [0; 128];
        self.sm_shared_ram = [0; 192];
        self.sm_access = [0; 0x18];
        self.sm_p0_dir = 0;
        self.sm_p1_dir = 0;
        self.sm_device_mode = [0; 32];
        self.sm_cts = 0;
        self.sm_timer_cycles = 0;
        self.sm_timer_prescaler = 0;
        self.sm_timer_counter = 0;
        self.sm_uart_rx_gotbyte = 0;
        self.sm_uart_rx_byte = 0;
        self.sm_uart_rx_delay = 0;
        self.ring = [[0; 2]; RING as usize];
    }

    /// 끔 (`sc55w_close`): 롬 적재 표시도 지운다.
    pub fn close(&mut self) {
        self.ready = false;
        self.have = 0;
    }

    /// 켜져 있나 (`sc55w_ready`). 롬이 엉뚱해서 표본이 안 나오면 꺼진다.
    pub fn ready(&self) -> bool {
        self.ready
    }

    pub fn model(&self) -> Sc55Model {
        self.model
    }

    /// 지금까지 `render` 가 돌린 MCU 명령 수 (진단, `sc55w_steps`).
    pub fn steps(&self) -> u32 {
        self.steps
    }

    /// MIDI 바이트 하나 (`sc55w_midi`).
    pub fn midi(&mut self, b: u8) {
        if self.ready {
            // 고리가 넘쳐 바이트를 버렸고 이제 거의 비었으면, 새 채널 메시지가 시작되는 자리에서 모든 채널에 서스테인 끄기 + 모든 음 끄기를 먼저 보낸다
            // (버려진 바이트 중 노트 오프가 있었으면 그 음이 끝없이 울린다). SysEx(F0~)·실시간(F8~)은 건드리지 않는다
            if self.panic_due && (0x80..0xF0).contains(&b) && self.uart_backlog() < 32 {
                self.panic_due = false;
                self.uart_panics = self.uart_panics.saturating_add(1);
                for x in all_notes_off_bytes() {
                    self.mcu_post_uart(x);
                }
            }
            self.mcu_post_uart(b);
        }
    }

    /// GS 리셋 SysEx (`sc55w_reset`) — 처리에 1 초 넘게(에뮬 시간) 걸린다.
    pub fn reset(&mut self) {
        const GS: [u8; 11] = [0xF0, 0x41, 0x10, 0x42, 0x12, 0x40, 0x00, 0x7F, 0x00, 0x41, 0xF7];
        for b in GS {
            self.midi(b);
        }
    }

    /// 표본 하나 더 (prev ← cur ← 새 것). 너무 오래 안 나오면 false.
    fn pull(&mut self) -> bool {
        let mut guard: u32 = 0;
        while self.rw == self.rr {
            self.mcu_step();
            self.steps = self.steps.wrapping_add(1);
            guard += 1;
            if guard > 200000 {
                self.ready = false;
                return false;
            }
        }
        self.prev = self.cur;
        self.cur = self.ring[(self.rr % RING) as usize];
        self.rr = self.rr.wrapping_add(1);
        self.rs.push(i32::from(self.cur[0]), i32::from(self.cur[1]));
        true
    }

    /// 48 kHz 스테레오 표본 `min(l.len(), r.len())` 개 (±32767). MK2 66207 Hz / MK1 64000 Hz → 48000 Hz.
    /// 표본을 꺼내는 박자는 9.0.23 `sc55w_render` 그대로고, 잇는 방법만 선형 보간 대신 거르는 변환([`crate::resample`], 2026-12-12)이다.
    pub fn render(&mut self, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len());
        for i in 0..n {
            if !self.ready {
                l[i] = 0;
                r[i] = 0;
                continue;
            }
            self.frac = self.frac.wrapping_add(self.step);
            while self.frac >= 0x10000 {
                self.frac -= 0x10000;
                if !self.pull() {
                    break;
                }
            }
            (l[i], r[i]) = self.rs.out(self.frac);
        }
    }

    /// 지금 소리를 내는 목소리 수 (앞면 VOICES 표시용 읽기 전용 값, 2026-12-12). PCM 칩이 키를 켜 둔 칸(`voice_mask`) 가운데
    /// 두 음량 단(TV, `ram2[칸][9]`·`[10]`)이 모두 들릴 만큼(위 7 비트가 0 이 아님) 남은 칸을 센다. 펌웨어는 놓은 소리의 키를
    /// 끄지 않고 음량만 0 으로 내리므로 키만 세면 뗀 뒤에도 남는다. 놓은 뒤 꼬리도 들리는 동안은 센다 (XP 의 `active_voices` 와 같은 뜻).
    /// 소리 계산은 건드리지 않고 칩 칸을 훑기만 한다.
    pub fn active_voices(&self) -> u8 {
        if !self.ready() {
            return 0;
        }
        let slots = usize::from(self.pcm.config_reg_3d & 31) + 1;
        let key = self.pcm.voice_mask & self.pcm.voice_mask_pending;
        let audible = |lv: u16| (lv & 0x7fff) >> 8 != 0;
        (0..slots.min(32))
            .filter(|&s| key >> s & 1 != 0 && self.pcm.ram2[s][7] & 0x20 != 0 && audible(self.pcm.ram2[s][9]) && audible(self.pcm.ram2[s][10]))
            .count() as u8
    }

    /// LCD 윗줄 16 글자 (악기 이름·SysEx 글자).
    pub fn lcd_text(&self) -> [u8; 16] {
        let mut o = [b' '; 16];
        for (i, c) in o.iter_mut().enumerate() {
            let d = self.lcd_data[3 + i];
            *c = if (0x20..0x7f).contains(&d) { d } else { b' ' };
        }
        o
    }

    /// 16x16 막대·점 그림 (비트 15 = 왼쪽, `sc55w_lcd_dots`).
    pub fn lcd_dots(&self) -> [u16; 16] {
        let mut dot = [0u16; 16];
        for i in 0..2usize {
            for j in 0..4usize {
                let ch = self.lcd_data[20 + j + i * 40];
                let f: &[u8] = if ch >= 16 {
                    &LCD_FONT[usize::from(ch - 16)]
                } else {
                    &self.lcd_cg[(usize::from(ch & 7)) * 8..(usize::from(ch & 7)) * 8 + 8]
                };
                let w = if j == 3 { 1 } else { 5 };
                for row in 0..8usize {
                    for c in 0..w {
                        if f[row] & (1 << (4 - c)) != 0 {
                            dot[i * 8 + row] |= 0x8000u16 >> (j * 5 + c);
                        }
                    }
                }
            }
        }
        dot
    }

    // ------------------------------------------------------------------------------------------ 주소 공간 (mcu.c)
    #[inline]
    fn get_address(page: u8, address: u16) -> u32 {
        (u32::from(page) << 16) + u32::from(address)
    }

    /// 명령 바이트 읽기. 거의 늘 롬이라 `mcu_read` 의 롬 갈래(페이지 0 의 아래 32 KiB, 페이지 1~4·8·9·14·15)를 먼저 본다
    /// (P6 — 값은 `mcu_read` 와 같다. 롬 읽기는 부수 효과가 없다). 그 밖은 `mcu_read` 로.
    #[inline]
    fn read_code(&mut self) -> u8 {
        let cp = self.mcu.cp & 0xf;
        let pc = self.mcu.pc;
        if cp == 0 {
            if pc & 0x8000 == 0 {
                return self.rom1[usize::from(pc & 0x7fff)];
            }
        } else if (1u32 << cp) & 0xc31e != 0 {
            let address = Self::get_address(self.mcu.cp, pc);
            let mut address_rom = address & 0x3ffff;
            if address & 0x80000 != 0 {
                address_rom |= 0x40000;
            }
            return self.rom2[(address_rom as usize) & self.rom2_mask & 0x7ffff];
        }
        self.mcu_read(Self::get_address(self.mcu.cp, pc))
    }

    #[inline]
    fn read_code_advance(&mut self) -> u8 {
        let ret = self.read_code();
        self.mcu.pc = self.mcu.pc.wrapping_add(1);
        ret
    }

    fn get_vector_address(&mut self, vector: u32) -> u32 {
        self.mcu_read32(vector * 4)
    }

    fn get_page_for_register(&self, reg: u32) -> u32 {
        if reg >= 6 {
            u32::from(self.mcu.tp)
        } else if reg >= 4 {
            u32::from(self.mcu.ep)
        } else {
            u32::from(self.mcu.dp)
        }
    }

    fn control_register_write(&mut self, reg: u32, siz: u32, data: u32) {
        if siz != 0 {
            if reg == 0 {
                self.mcu.sr = data as u16;
                self.mcu.sr &= SR_MASK;
            } else if reg == 5 {
                self.mcu.dp = (data & 0xff) as u8;
            } else if reg == 4 {
                self.mcu.ep = (data & 0xff) as u8;
            } else if reg == 3 {
                self.mcu.br = (data & 0xff) as u8;
            }
        } else if reg == 1 {
            self.mcu.sr &= !0xff;
            self.mcu.sr |= (data & 0xff) as u16;
            self.mcu.sr &= SR_MASK;
        } else if reg == 3 {
            self.mcu.br = data as u8;
        } else if reg == 4 {
            self.mcu.ep = data as u8;
        } else if reg == 5 {
            self.mcu.dp = data as u8;
        } else if reg == 7 {
            self.mcu.tp = data as u8;
        }
    }

    fn control_register_read(&mut self, reg: u32, siz: u32) -> u32 {
        let mut ret: u32 = 0;
        if siz != 0 {
            if reg == 0 {
                ret = u32::from(self.mcu.sr & SR_MASK);
            } else if reg == 5 {
                ret = u32::from(self.mcu.dp) | (u32::from(self.mcu.dp) << 8);
            } else if reg == 4 {
                ret = u32::from(self.mcu.ep) | (u32::from(self.mcu.ep) << 8);
            } else if reg == 3 {
                ret = u32::from(self.mcu.br) | (u32::from(self.mcu.br) << 8);
            }
            ret &= 0xffff;
        } else {
            if reg == 1 {
                ret = u32::from(self.mcu.sr & SR_MASK);
            } else if reg == 3 {
                ret = u32::from(self.mcu.br);
            } else if reg == 4 {
                ret = u32::from(self.mcu.ep);
            } else if reg == 5 {
                ret = u32::from(self.mcu.dp);
            } else if reg == 7 {
                ret = u32::from(self.mcu.tp);
            }
            ret &= 0xff;
        }
        ret
    }

    #[inline]
    fn set_status(&mut self, condition: bool, mask: u16) {
        if condition {
            self.mcu.sr |= mask;
        } else {
            self.mcu.sr &= !mask;
        }
    }

    fn push_stack(&mut self, data: u16) {
        if self.mcu.r[7] & 1 != 0 {
            self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
        }
        self.mcu.r[7] = self.mcu.r[7].wrapping_sub(2);
        self.mcu_write16(u32::from(self.mcu.r[7]), data);
    }

    fn pop_stack(&mut self) -> u16 {
        if self.mcu.r[7] & 1 != 0 {
            self.interrupt_exception(EXCEPTION_SOURCE_ADDRESS_ERROR);
        }
        let ret = self.mcu_read16(u32::from(self.mcu.r[7]));
        self.mcu.r[7] = self.mcu.r[7].wrapping_add(2);
        ret
    }

    /// 아날로그 입력 핀 (`MCU_AnalogReadPin`). 단추·슬라이더·리모컨 없음 → 리모컨 0, 스위치는 3번 자리.
    fn analog_read_pin(&self, pin: u32) -> u16 {
        // READ_RCU 는 RCU_Read() == 0 이라 늘 ANALOG_LEVEL_RCU_LOW = 0
        if self.variant == Sc55Variant::Scc1a {
            0 // SCC-1A: 전면판·배터리가 없어 전부 0
        } else if self.mk1 {
            // SC-155 는 슬라이더를 P9DR 로 골라 읽는데 슬라이더가 가운데 값(없음)이라, 고르면 0 이 읽힌다
            let p9 = self.dev_register[DEV_P9DR];
            if self.variant == Sc55Variant::Sc155 && (p9 & 1 != 0 || (pin == 7 && p9 & 2 != 0)) {
                0
            } else if pin == 7 {
                ANALOG_LEVEL_BATTERY
            } else {
                0
            }
        } else if pin == 7 {
            match (self.io_sd >> 2) & 3 {
                0 => ANALOG_LEVEL_BATTERY,
                1 => 0,
                2 => ANALOG_LEVEL_SW_3, // sw_pos = 3
                _ => 0,
            }
        } else {
            0
        }
    }

    fn analog_sample(&mut self, channel: u32) {
        let value = i32::from(self.analog_read_pin(channel));
        let dest = ((channel << 1) & 6) as usize;
        self.dev_register[DEV_ADDRAH + dest] = (value >> 2) as u8;
        self.dev_register[DEV_ADDRAL + dest] = ((value << 6) & 0xc0) as u8;
    }

    fn mcu_update_analog(&mut self, cycles: u64) {
        let ctrl = i32::from(self.dev_register[DEV_ADCSR]);
        let isscan = ctrl & 16 != 0;

        if ctrl & 0x20 != 0 {
            if self.analog_end_time == 0 {
                self.analog_end_time = cycles + 200;
            } else if self.analog_end_time < cycles {
                if isscan {
                    let base = ctrl & 4;
                    for i in 0..=(ctrl & 3) {
                        self.analog_sample((base + i) as u32);
                    }
                    self.analog_end_time = cycles + 200;
                } else {
                    self.analog_sample((ctrl & 7) as u32);
                    self.dev_register[DEV_ADCSR] &= !0x20;
                    self.analog_end_time = 0;
                }
                self.dev_register[DEV_ADCSR] |= 0x80;
                if ctrl & 0x40 != 0 {
                    self.interrupt_set_request(INTERRUPT_SOURCE_ANALOG, 1);
                }
            }
        } else {
            self.analog_end_time = 0;
        }
    }

    // ------------------------------------------------------------------------------------------ 장치 레지스터
    fn mcu_device_write(&mut self, address: u32, data: u8) {
        let address = (address & 0x7f) as usize;
        if (0x10..0x40).contains(&address) {
            self.timer_write(address as u32, data);
            return;
        }
        if (0x50..0x55).contains(&address) {
            self.timer2_write(address, data);
            return;
        }
        match address {
            DEV_ADCSR => {
                self.dev_register[address] &= !0x7f;
                self.dev_register[address] |= data & 0x7f;
                if data & 0x80 == 0 && self.adf_rd != 0 {
                    self.dev_register[address] &= !0x80;
                    self.interrupt_set_request(INTERRUPT_SOURCE_ANALOG, 0);
                }
                if data & 0x40 == 0 {
                    self.interrupt_set_request(INTERRUPT_SOURCE_ANALOG, 0);
                }
                return;
            }
            DEV_SSR => {
                if data & 0x80 == 0 && (self.ssr_rd & 0x80) != 0 {
                    self.dev_register[address] &= !0x80;
                    self.uart_tx_delay = self.mcu.cycles + 3000;
                    self.interrupt_set_request(INTERRUPT_SOURCE_UART_TX, 0);
                }
                if data & 0x40 == 0 && (self.ssr_rd & 0x40) != 0 {
                    self.uart_rx_delay = self.mcu.cycles + 3000;
                    self.dev_register[address] &= !0x40;
                    self.interrupt_set_request(INTERRUPT_SOURCE_UART_RX, 0);
                }
                if data & 0x20 == 0 && (self.ssr_rd & 0x20) != 0 {
                    self.dev_register[address] &= !0x20;
                }
                if data & 0x10 == 0 && (self.ssr_rd & 0x10) != 0 {
                    self.dev_register[address] &= !0x10;
                }
            }
            _ => {}
        }
        self.dev_register[address] = data;
    }

    fn mcu_device_read(&mut self, address: u32) -> u8 {
        let address = (address & 0x7f) as usize;
        if (0x10..0x40).contains(&address) {
            return self.timer_read(address as u32);
        }
        if (0x50..0x55).contains(&address) {
            return self.timer_read2(address);
        }
        match address {
            DEV_ADCSR => {
                self.adf_rd = i32::from(self.dev_register[address] & 0x80 != 0);
                self.dev_register[address]
            }
            DEV_SSR => {
                self.ssr_rd = i32::from(self.dev_register[address]);
                self.dev_register[address]
            }
            DEV_RDR => self.uart_rx_byte,
            0x00 => 0xff,
            0x0e => 0xff, // DEV_P7DR: !mcu_jv880
            DEV_P9DR => {
                let mut cfg = 0;
                if !self.mk1 {
                    cfg = 2; // mcu_sc155 ? 0 : 2
                }
                let dir = i32::from(self.dev_register[DEV_P9DDR]);
                let mut val = cfg & (dir ^ 0xff);
                val |= i32::from(self.dev_register[DEV_P9DR]) & dir;
                val as u8
            }
            _ => self.dev_register[address],
        }
    }

    fn mcu_device_reset(&mut self) {
        self.dev_register[DEV_RAME] = 0x80;
        self.dev_register[DEV_SSR] = 0x80;
    }

    // ------------------------------------------------------------------------------------------ 읽기·쓰기
    fn mcu_read(&mut self, address: u32) -> u8 {
        let mut address_rom = address & 0x3ffff;
        if address & 0x80000 != 0 {
            address_rom |= 0x40000; // && !mcu_jv880
        }
        let page = ((address >> 16) & 0xf) as u8;
        let address = address & 0xffff;
        let ret: u8;
        match page {
            0 => {
                if address & 0x8000 == 0 {
                    ret = self.rom1[(address & 0x7fff) as usize];
                } else if !self.mk1 {
                    let base: u32 = 0xe000;
                    if address >= base && address < (base | 0x400) {
                        ret = self.pcm_read(address & 0x3f);
                    } else if !self.variant.direct_midi() && (0xec00..0xf000).contains(&address) {
                        ret = self.sm_sys_read(address & 0xff);
                    } else if address >= 0xff80 {
                        ret = self.mcu_device_read(address & 0x7f);
                    } else if (0xfb80..0xff80).contains(&address) && (self.dev_register[DEV_RAME] & 0x80) != 0 {
                        ret = self.ram[((address - 0xfb80) & 0x3ff) as usize];
                    } else if (0x8000..0xe000).contains(&address) {
                        ret = self.sram[(address & 0x7fff) as usize];
                    } else if address == (base | 0x402) {
                        ret = self.ga_int_trigger as u8;
                        self.ga_int_trigger = 0;
                        self.interrupt_set_request(INTERRUPT_SOURCE_IRQ1, 0);
                    } else {
                        ret = 0xff;
                    }
                } else if (0xe000..0xe040).contains(&address) {
                    ret = self.pcm_read(address & 0x3f);
                } else if address >= 0xff80 {
                    ret = self.mcu_device_read(address & 0x7f);
                } else if (0xfb80..0xff80).contains(&address) && (self.dev_register[DEV_RAME] & 0x80) != 0 {
                    ret = self.ram[((address - 0xfb80) & 0x3ff) as usize];
                } else if (0x8000..0xe000).contains(&address) {
                    ret = self.sram[(address & 0x7fff) as usize];
                } else if (0xf000..0xf100).contains(&address) {
                    self.io_sd = (address & 0xff) as u8;
                    if self.variant == Sc55Variant::Scc1a {
                        return 0xff; // SCC-1A: 전면판 없음 (원본 mcu_cm300)
                    }

                    self.lcd_enable_set(u32::from((self.io_sd & 8) != 0));

                    let mut data: u8 = 0xff;
                    let button_pressed = self.mcu_button_pressed;

                    if self.io_sd & 1 == 0 {
                        data &= (((button_pressed >> 0) & 255) ^ 255) as u8;
                    }
                    if self.io_sd & 2 == 0 {
                        data &= (((button_pressed >> 8) & 255) ^ 255) as u8;
                    }
                    if self.io_sd & 4 == 0 {
                        data &= (((button_pressed >> 16) & 255) ^ 255) as u8;
                    }
                    if self.io_sd & 8 == 0 {
                        data &= (((button_pressed >> 24) & 255) ^ 255) as u8;
                    }
                    return data;
                } else if address == 0xf106 {
                    ret = self.ga_int_trigger as u8;
                    self.ga_int_trigger = 0;
                    self.interrupt_set_request(INTERRUPT_SOURCE_IRQ1, 0);
                } else {
                    ret = 0xff;
                }
            }
            1..=4 | 8 | 9 | 14 | 15 => {
                ret = self.rom2[(address_rom as usize) & self.rom2_mask & 0x7ffff]; // rom2_mask <= 0x7ffff (경계 검사 없앰)
            }
            10 | 11 => {
                if !self.mk1 {
                    ret = self.sram[(address & 0x7fff) as usize];
                } else {
                    ret = 0xff;
                }
            }
            12 | 13 => ret = 0xff,
            5 => {
                if self.mk1 {
                    ret = self.sram[(address & 0x7fff) as usize];
                } else {
                    ret = 0xff;
                }
            }
            _ => ret = 0x00,
        }
        ret
    }

    fn mcu_read16(&mut self, address: u32) -> u16 {
        let address = address & !1;
        let b0 = u16::from(self.mcu_read(address));
        let b1 = u16::from(self.mcu_read(address.wrapping_add(1)));
        (b0 << 8) + b1
    }

    fn mcu_read32(&mut self, address: u32) -> u32 {
        let address = address & !3;
        let b0 = u32::from(self.mcu_read(address));
        let b1 = u32::from(self.mcu_read(address.wrapping_add(1)));
        let b2 = u32::from(self.mcu_read(address.wrapping_add(2)));
        let b3 = u32::from(self.mcu_read(address.wrapping_add(3)));
        (b0 << 24) + (b1 << 16) + (b2 << 8) + b3
    }

    fn mcu_write(&mut self, address: u32, value: u8) {
        let page = ((address >> 16) & 0xf) as u8;
        let address = address & 0xffff;
        if page == 0 {
            if address & 0x8000 != 0 {
                if !self.mk1 {
                    let base: u32 = 0xe000;
                    if address >= (base | 0x400) && address < (base | 0x800) {
                        if address == (base | 0x404) || address == (base | 0x405) {
                            self.lcd_write(address & 1, value);
                        } else if address == (base | 0x401) {
                            self.io_sd = value;
                            self.lcd_enable_set(u32::from((value & 1) == 0));
                        } else if address == (base | 0x402) {
                            self.ga_int_enable = i32::from(value) << 1;
                        }
                    } else if address >= base && address < (base | 0x400) {
                        self.pcm_write(address & 0x3f, value);
                    } else if !self.variant.direct_midi() && (0xec00..0xf000).contains(&address) {
                        self.sm_sys_write(address & 0xff, value);
                    } else if address >= 0xff80 {
                        self.mcu_device_write(address & 0x7f, value);
                    } else if (0xfb80..0xff80).contains(&address) && (self.dev_register[DEV_RAME] & 0x80) != 0 {
                        self.ram[((address - 0xfb80) & 0x3ff) as usize] = value;
                    } else if (0x8000..0xe000).contains(&address) {
                        self.sram[(address & 0x7fff) as usize] = value;
                    }
                } else if (0xe000..0xe040).contains(&address) {
                    self.pcm_write(address & 0x3f, value);
                } else if address >= 0xff80 {
                    self.mcu_device_write(address & 0x7f, value);
                } else if (0xfb80..0xff80).contains(&address) && (self.dev_register[DEV_RAME] & 0x80) != 0 {
                    self.ram[((address - 0xfb80) & 0x3ff) as usize] = value;
                } else if (0x8000..0xe000).contains(&address) {
                    self.sram[(address & 0x7fff) as usize] = value;
                } else if (0xf000..0xf100).contains(&address) {
                    self.io_sd = (address & 0xff) as u8;
                    self.lcd_enable_set(u32::from((self.io_sd & 8) != 0));
                } else if address == 0xf105 {
                    self.lcd_write(0, value);
                    self.ga_lcd_counter = 500;
                } else if address == 0xf104 {
                    self.lcd_write(1, value);
                    self.ga_lcd_counter = 500;
                } else if address == 0xf107 {
                    self.io_sd = value;
                }
            }
        } else if page == 5 && self.mk1 {
            self.sram[(address & 0x7fff) as usize] = value;
        } else if page == 10 && !self.mk1 {
            self.sram[(address & 0x7fff) as usize] = value;
        }
    }

    fn mcu_write16(&mut self, address: u32, value: u16) {
        let address = address & !1;
        self.mcu_write(address, (value >> 8) as u8);
        self.mcu_write(address.wrapping_add(1), (value & 0xff) as u8);
    }

    // ------------------------------------------------------------------------------------------ 한 걸음
    fn mcu_read_instruction(&mut self) {
        let operand = self.read_code_advance();

        self.operand_dispatch(operand);

        if self.mcu.sr & STATUS_T != 0 {
            self.interrupt_exception(EXCEPTION_SOURCE_TRACE);
        }
    }

    fn mcu_reset(&mut self) {
        self.mcu = Mcu::new();
        self.mcu.sr = 0x700;

        let reset_address = self.get_vector_address(VECTOR_RESET);
        self.mcu.cp = ((reset_address >> 16) & 0xff) as u8;
        self.mcu.pc = (reset_address & 0xffff) as u16;

        self.mcu.exception_pending = -1;

        self.mcu_device_reset();

        if self.mk1 {
            self.ga_int_enable = 255;
        }
    }

    fn mcu_post_uart(&mut self, data: u8) {
        let next = (self.uart_write_ptr + 1) % UART_BUFFER_SIZE;
        if next == self.uart_read_ptr {
            // 가득 참: 쓰는 자리가 읽는 자리를 따라잡으면 "빈 고리"로 보여 밀린 8 KiB 가 통째로 사라지므로, 새 바이트를 버린다 (2026-12-13 점검 14번)
            self.uart_dropped = self.uart_dropped.saturating_add(1);
            self.panic_due = true;
            return;
        }
        self.uart_buffer[self.uart_write_ptr as usize] = data;
        self.uart_write_ptr = next;
    }

    /// 입력 고리가 가득 차서 버린 바이트 수 (진단)
    pub fn uart_dropped(&self) -> u32 {
        self.uart_dropped
    }

    /// 입력 고리에 쌓여 아직 MCU 가 안 읽은 바이트 수 (진단)
    pub fn uart_backlog(&self) -> u32 {
        (self.uart_write_ptr + UART_BUFFER_SIZE - self.uart_read_ptr) % UART_BUFFER_SIZE
    }

    fn mcu_update_uart_rx(&mut self) {
        if self.dev_register[DEV_SCR] & 16 == 0 {
            return; // RX disabled
        }
        if self.uart_write_ptr == self.uart_read_ptr {
            return; // no byte
        }
        if self.dev_register[DEV_SSR] & 0x40 != 0 {
            return;
        }
        if self.mcu.cycles < self.uart_rx_delay {
            return;
        }
        self.uart_rx_byte = self.uart_buffer[self.uart_read_ptr as usize];
        self.uart_read_ptr = (self.uart_read_ptr + 1) % UART_BUFFER_SIZE;
        self.dev_register[DEV_SSR] |= 0x40;
        self.interrupt_set_request(INTERRUPT_SOURCE_UART_RX, u32::from((self.dev_register[DEV_SCR] & 0x40) != 0));
    }

    fn mcu_update_uart_tx(&mut self) {
        if self.dev_register[DEV_SCR] & 32 == 0 {
            return; // TX disabled
        }
        if self.dev_register[DEV_SSR] & 0x80 != 0 {
            return;
        }
        if self.mcu.cycles < self.uart_tx_delay {
            return;
        }
        self.dev_register[DEV_SSR] |= 0x80;
        self.interrupt_set_request(INTERRUPT_SOURCE_UART_TX, u32::from((self.dev_register[DEV_SCR] & 0x80) != 0));
    }

    /// 명령 하나 + 주변 장치 (원본 `MCU_Step` = work_thread 고리 한 바퀴).
    fn mcu_step(&mut self) {
        if self.mcu.ex_ignore == 0 {
            self.interrupt_handle();
        } else {
            self.mcu.ex_ignore = 0;
        }
        if self.mcu.sleep == 0 {
            self.mcu_read_instruction();
        }
        self.mcu.cycles += 12; // FIXME: assume 12 cycles per instruction
        let cycles = self.mcu.cycles;
        self.pcm_update(cycles);
        self.timer_clock(cycles);
        if !self.mk1 && !self.variant.direct_midi() {
            self.sm_update(cycles);
        } else {
            self.mcu_update_uart_rx();
            self.mcu_update_uart_tx();
        }
        self.mcu_update_analog(cycles);
        if self.mk1 && self.ga_lcd_counter != 0 {
            self.ga_lcd_counter -= 1;
            if self.ga_lcd_counter == 0 {
                self.mcu_ga_set_ga_int(1, 0);
                self.mcu_ga_set_ga_int(1, 1);
            }
        }
    }

    /// P1 읽기 (서브 MCU 가 부름): 단추 줄. 단추 없음 → 늘 0xff.
    fn mcu_read_p1(&mut self) -> u8 {
        let mut data: u8 = 0xff;
        let button_pressed = self.mcu_button_pressed;

        if self.mcu_p0_data & 1 == 0 {
            data &= (((button_pressed >> 0) & 255) ^ 255) as u8;
        }
        if self.mcu_p0_data & 2 == 0 {
            data &= (((button_pressed >> 8) & 255) ^ 255) as u8;
        }
        if self.mcu_p0_data & 4 == 0 {
            data &= (((button_pressed >> 16) & 255) ^ 255) as u8;
        }
        if self.mcu_p0_data & 8 == 0 {
            data &= (((button_pressed >> 24) & 255) ^ 255) as u8;
        }
        data
    }

    fn mcu_read_p0(&mut self) -> u8 {
        0xff
    }

    fn mcu_write_p0(&mut self, data: u8) {
        self.mcu_p0_data = data;
    }

    fn mcu_write_p1(&mut self, data: u8) {
        self.mcu_p1_data = data;
    }

    /// PCM 칩이 낸 표본 하나 (`MCU_PostSample` → `sc55w_post`).
    fn mcu_post_sample(&mut self, sample: [i32; 2]) {
        let mut l = sample[0] >> 15;
        l = l.clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        let mut r = sample[1] >> 15;
        r = r.clamp(i32::from(i16::MIN), i32::from(i16::MAX));
        if self.rw.wrapping_sub(self.rr) < RING {
            self.ring[(self.rw % RING) as usize] = [l as i16, r as i16];
            self.rw = self.rw.wrapping_add(1);
        }
    }

    fn mcu_ga_set_ga_int(&mut self, line: usize, value: i32) {
        // guesswork
        if value != 0 && self.ga_int[line] == 0 && (self.ga_int_enable & (1 << line)) != 0 {
            self.ga_int_trigger = line as i32;
        }
        self.ga_int[line] = value;

        self.interrupt_set_request(INTERRUPT_SOURCE_IRQ1, u32::from(self.ga_int_trigger != 0));
    }

    // ------------------------------------------------------------------------------------------ 인터럽트 (mcu_interrupt.c)
    fn interrupt_start(&mut self, mask: i32) {
        self.push_stack(self.mcu.pc);
        self.push_stack(u16::from(self.mcu.cp));
        self.push_stack(self.mcu.sr);
        self.mcu.sr &= !STATUS_T;
        if mask >= 0 {
            self.mcu.sr &= !STATUS_INT_MASK;
            self.mcu.sr |= (mask << 8) as u16;
        }
        self.mcu.sleep = 0;
    }

    fn interrupt_set_request(&mut self, interrupt: usize, value: u32) {
        self.mcu.interrupt_pending[interrupt] = value as u8;
    }

    fn interrupt_exception(&mut self, exception: u32) {
        self.mcu.exception_pending = exception as i32;
    }

    fn interrupt_trapa(&mut self, vector: u32) {
        self.mcu.trapa_pending[vector as usize] = 1;
    }

    fn interrupt_start_vector(&mut self, vector: u32, mask: i32) {
        let address = self.get_vector_address(vector);
        self.interrupt_start(mask);
        self.mcu.cp = (address >> 16) as u8;
        self.mcu.pc = address as u16;
    }

    fn interrupt_handle(&mut self) {
        // 아무것도 걸려 있지 않으면 아래 고리들은 아무 일도 안 한다 (P6 빠른 길 — 결과 같음)
        if self.mcu.exception_pending < 0
            && u128::from_ne_bytes(self.mcu.trapa_pending) == 0
            && self.mcu.interrupt_pending.iter().fold(0u8, |a, &b| a | b) == 0
        {
            return;
        }
        for i in 0..16usize {
            if self.mcu.trapa_pending[i] != 0 {
                self.mcu.trapa_pending[i] = 0;
                self.interrupt_start_vector(VECTOR_TRAPA_0 + i as u32, -1);
                return;
            }
        }
        if self.mcu.exception_pending >= 0 {
            match self.mcu.exception_pending as u32 {
                EXCEPTION_SOURCE_ADDRESS_ERROR => self.interrupt_start_vector(VECTOR_ADDRESS_ERROR, -1),
                EXCEPTION_SOURCE_INVALID_INSTRUCTION => self.interrupt_start_vector(VECTOR_INVALID_INSTRUCTION, -1),
                EXCEPTION_SOURCE_TRACE => self.interrupt_start_vector(VECTOR_TRACE, -1),
                _ => {}
            }
            self.mcu.exception_pending = -1;
            return;
        }
        if self.mcu.interrupt_pending[INTERRUPT_SOURCE_NMI] != 0 {
            self.interrupt_start_vector(VECTOR_NMI, 7);
            return;
        }
        let mask = i32::from((self.mcu.sr >> 8) & 7);
        for i in (INTERRUPT_SOURCE_NMI + 1)..INTERRUPT_SOURCE_MAX {
            let mut vector: i32 = -1;
            let mut level: i32 = 0;
            if self.mcu.interrupt_pending[i] == 0 {
                continue;
            }
            let dr = &self.dev_register;
            match i {
                INTERRUPT_SOURCE_IRQ0 => {
                    if dr[DEV_P1CR] & 0x20 == 0 {
                        continue;
                    }
                    vector = VECTOR_IRQ0 as i32;
                    level = i32::from((dr[DEV_IPRA] >> 4) & 7);
                }
                INTERRUPT_SOURCE_IRQ1 => {
                    if dr[DEV_P1CR] & 0x40 == 0 {
                        continue;
                    }
                    vector = VECTOR_IRQ1 as i32;
                    level = i32::from(dr[DEV_IPRA] & 7);
                }
                INTERRUPT_SOURCE_FRT0_OCIA => {
                    vector = VECTOR_INTERNAL_INTERRUPT_94 as i32;
                    level = i32::from((dr[DEV_IPRB] >> 4) & 7);
                }
                INTERRUPT_SOURCE_FRT0_OCIB => {
                    vector = VECTOR_INTERNAL_INTERRUPT_98 as i32;
                    level = i32::from((dr[DEV_IPRB] >> 4) & 7);
                }
                INTERRUPT_SOURCE_FRT0_FOVI => {
                    vector = VECTOR_INTERNAL_INTERRUPT_9C as i32;
                    level = i32::from((dr[DEV_IPRB] >> 4) & 7);
                }
                INTERRUPT_SOURCE_FRT1_OCIA => {
                    vector = VECTOR_INTERNAL_INTERRUPT_A4 as i32;
                    level = i32::from(dr[DEV_IPRB] & 7);
                }
                INTERRUPT_SOURCE_FRT1_OCIB => {
                    vector = VECTOR_INTERNAL_INTERRUPT_A8 as i32;
                    level = i32::from(dr[DEV_IPRB] & 7);
                }
                INTERRUPT_SOURCE_FRT1_FOVI => {
                    vector = VECTOR_INTERNAL_INTERRUPT_AC as i32;
                    level = i32::from(dr[DEV_IPRB] & 7);
                }
                INTERRUPT_SOURCE_FRT2_OCIA => {
                    vector = VECTOR_INTERNAL_INTERRUPT_B4 as i32;
                    level = i32::from((dr[DEV_IPRC] >> 4) & 7);
                }
                INTERRUPT_SOURCE_FRT2_OCIB => {
                    vector = VECTOR_INTERNAL_INTERRUPT_B8 as i32;
                    level = i32::from((dr[DEV_IPRC] >> 4) & 7);
                }
                INTERRUPT_SOURCE_FRT2_FOVI => {
                    vector = VECTOR_INTERNAL_INTERRUPT_BC as i32;
                    level = i32::from((dr[DEV_IPRC] >> 4) & 7);
                }
                INTERRUPT_SOURCE_TIMER_CMIA => {
                    vector = VECTOR_INTERNAL_INTERRUPT_C0 as i32;
                    level = i32::from(dr[DEV_IPRC] & 7);
                }
                INTERRUPT_SOURCE_TIMER_CMIB => {
                    vector = VECTOR_INTERNAL_INTERRUPT_C4 as i32;
                    level = i32::from(dr[DEV_IPRC] & 7);
                }
                INTERRUPT_SOURCE_TIMER_OVI => {
                    vector = VECTOR_INTERNAL_INTERRUPT_C8 as i32;
                    level = i32::from(dr[DEV_IPRC] & 7);
                }
                INTERRUPT_SOURCE_ANALOG => {
                    vector = VECTOR_INTERNAL_INTERRUPT_E0 as i32;
                    level = i32::from(dr[DEV_IPRD] & 7);
                }
                INTERRUPT_SOURCE_UART_RX => {
                    vector = VECTOR_INTERNAL_INTERRUPT_D4 as i32;
                    level = i32::from((dr[DEV_IPRD] >> 4) & 7);
                }
                INTERRUPT_SOURCE_UART_TX => {
                    vector = VECTOR_INTERNAL_INTERRUPT_D8 as i32;
                    level = i32::from((dr[DEV_IPRD] >> 4) & 7);
                }
                _ => {}
            }

            if mask < level {
                self.interrupt_start_vector(vector as u32, level);
                return;
            }
        }
    }

    // ------------------------------------------------------------------------------------------ 타이머 (mcu_timer.c)
    fn timer_reset(&mut self) {
        self.timer_cycles = 0;
        self.timer_tempreg = 0;
        self.frt = [Frt::new(); 3];
        self.timer = Tmr::new();
        self.timer_rebase();
    }

    /// 지금 `timer_cycles` 를 모든 타이머의 현재 자리로 삼고 다음 사건을 다시 계산 (리셋·기종 바꿈·시험이 상태를 직접 쓴 뒤).
    fn timer_rebase(&mut self) {
        self.tpos = [self.timer_cycles; 4];
        self.timer_renext();
    }

    /// 모든 타이머를 `timer_cycles` 까지 따라잡음 — 레지스터를 읽거나 쓰기 전에 (원본이 이 자리에 가졌을 상태).
    fn timer_sync(&mut self) {
        let t = self.timer_cycles;
        for i in 0..4 {
            self.timer_advance(i, t);
        }
        self.timer_renext();
    }

    /// 타이머별 다음 사건 틱과 그 최솟값을 다시 계산.
    fn timer_renext(&mut self) {
        let mut ne = u64::MAX;
        for i in 0..4 {
            let t = self.timer_next_of(i);
            self.tnext[i] = t;
            ne = ne.min(t);
        }
        self.next_event = ne;
    }

    /// FRT `i` 의 틱 나눗수 − 1.
    #[inline]
    fn frt_mask(&self, i: usize) -> u64 {
        match self.frt[i].tcr & 3 {
            0 => 3,
            1 => 7,
            2 => 31,
            _ => {
                if self.mk1 {
                    3
                } else {
                    1
                }
            }
        }
    }

    /// 8비트 타이머의 틱 나눗수 − 1 (멈춤이면 `None`).
    #[inline]
    fn tmr_mask(&self) -> Option<u64> {
        match self.timer.tcr & 7 {
            0 | 4 => None,
            1 => Some(7),
            2 => Some(63),
            3 => Some(1023),
            _ => {
                if self.mk1 {
                    Some(3)
                } else {
                    Some(1)
                }
            }
        }
    }

    /// 이 틱이 "사건" 인가 — 비교값에 닿았거나 넘치거나, 켜진 인터럽트의 플래그가 이미 서 있어 틱마다 요청을 다시 세워야 함.
    #[inline]
    fn frt_eventful(&self, i: usize) -> bool {
        let f = &self.frt[i];
        f.frc == f.ocra || f.frc == f.ocrb || f.frc == 0xffff || (f.tcr & f.tcsr & 0x70) != 0
    }

    #[inline]
    fn tmr_eventful(&self) -> bool {
        let t = &self.timer;
        t.tcnt == t.tcora || t.tcnt == t.tcorb || t.tcnt == 0xff || (t.tcr & t.tcsr & 0xe0) != 0
    }

    /// 인터럽트가 모두 꺼진 8비트 타이머는 레지스터를 만질 때까지 눈에 안 보이는 변화뿐 (`TIMER_TmrQuiet`).
    #[inline]
    fn tmr_quiet(&self) -> bool {
        self.timer.tcr & 0xe0 == 0
    }

    /// 타이머 `i`(0~2 FRT, 3 = 8비트)의 다음 사건 틱 (`TIMER_NextEventOf`).
    fn timer_next_of(&self, i: usize) -> u64 {
        let t = self.tpos[i];
        if i < 3 {
            let m = self.frt_mask(i);
            let first = (t + m) & !m;
            let mut d = 0u64;
            if !self.frt_eventful(i) {
                let f = &self.frt[i];
                let da = u64::from(f.ocra.wrapping_sub(f.frc));
                let db = u64::from(f.ocrb.wrapping_sub(f.frc));
                let dv = u64::from(0xffff - f.frc);
                d = da.min(db).min(dv);
            }
            return first + d * (m + 1);
        }
        let Some(m) = self.tmr_mask() else {
            return u64::MAX;
        };
        if self.tmr_quiet() {
            return u64::MAX;
        }
        let first = (t + m) & !m;
        let mut d = 0u64;
        if !self.tmr_eventful() {
            let tm = &self.timer;
            let da = u64::from(tm.tcora.wrapping_sub(tm.tcnt));
            let db = u64::from(tm.tcorb.wrapping_sub(tm.tcnt));
            let dv = u64::from(0xff - tm.tcnt);
            d = da.min(db).min(dv);
        }
        first + d * (m + 1)
    }

    /// 타이머 `i` 를 틱 `t1` 직전까지 돌림 (`TIMER_AdvanceFrt`·`TIMER_AdvanceTmr`) — 사건 틱만 원래 논리로, 사이는 한 번에.
    fn timer_advance(&mut self, i: usize, t1: u64) {
        let t0 = self.tpos[i];
        if t1 <= t0 {
            return;
        }
        if i < 3 {
            let m = self.frt_mask(i);
            let mut n = ticks_in(t0, t1, m);
            while n > 0 {
                if self.frt_eventful(i) {
                    self.frt_tick(i);
                    n -= 1;
                    continue;
                }
                let f = self.frt[i];
                let da = u64::from(f.ocra.wrapping_sub(f.frc));
                let db = u64::from(f.ocrb.wrapping_sub(f.frc));
                let dv = u64::from(0xffff - f.frc);
                let k = da.min(db).min(dv).min(n);
                self.frt[i].frc = f.frc + k as u16;
                n -= k;
            }
        } else if let Some(m) = self.tmr_mask() {
            let mut n = ticks_in(t0, t1, m);
            if n > 1024 && self.tmr_quiet() {
                // 인터럽트가 다 꺼져 있으면 카운터는 틱 수만의 함수 — 한 바퀴(최대 256 틱)가 돈 뒤엔 플래그도 더 안 바뀌므로 바퀴째 건너뜀
                self.tmr_step(512);
                n -= 512;
                let c0 = self.timer.tcnt;
                let mut len = 0u64;
                loop {
                    self.tmr_step(1);
                    len += 1;
                    n -= 1;
                    if self.timer.tcnt == c0 {
                        break;
                    }
                }
                n %= len;
            }
            self.tmr_step(n);
        }
        self.tpos[i] = t1;
    }

    /// 8비트 타이머를 자기 틱 `n` 번 (`TIMER_StepTmr`).
    fn tmr_step(&mut self, mut n: u64) {
        while n > 0 {
            if self.tmr_eventful() {
                self.timer8_tick();
                n -= 1;
                continue;
            }
            let tm = self.timer;
            let da = u64::from(tm.tcora.wrapping_sub(tm.tcnt));
            let db = u64::from(tm.tcorb.wrapping_sub(tm.tcnt));
            let dv = u64::from(0xff - tm.tcnt);
            let k = da.min(db).min(dv).min(n);
            self.timer.tcnt = tm.tcnt + k as u8;
            n -= k;
        }
    }

    fn timer_write(&mut self, address: u32, data: u8) {
        let t = (address >> 4).wrapping_sub(1);
        if t > 2 {
            return;
        }
        let t = t as usize;
        let address = address & 0x0f;
        self.timer_sync();
        match address {
            0x00 => self.frt[t].tcr = data,
            0x01 => {
                self.frt[t].tcsr &= !0xf;
                self.frt[t].tcsr |= data & 0xf;
                if data & 0x10 == 0 && self.frt[t].status_rd & 0x10 != 0 {
                    self.frt[t].tcsr &= !0x10;
                    self.frt[t].status_rd &= !0x10;
                    self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_FOVI + t * 4, 0);
                }
                if data & 0x20 == 0 && self.frt[t].status_rd & 0x20 != 0 {
                    self.frt[t].tcsr &= !0x20;
                    self.frt[t].status_rd &= !0x20;
                    self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_OCIA + t * 4, 0);
                }
                if data & 0x40 == 0 && self.frt[t].status_rd & 0x40 != 0 {
                    self.frt[t].tcsr &= !0x40;
                    self.frt[t].status_rd &= !0x40;
                    self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_OCIB + t * 4, 0);
                }
            }
            0x02 | 0x04 | 0x06 | 0x08 => self.timer_tempreg = data,
            0x03 => self.frt[t].frc = (u16::from(self.timer_tempreg) << 8) | u16::from(data),
            0x05 => self.frt[t].ocra = (u16::from(self.timer_tempreg) << 8) | u16::from(data),
            0x07 => self.frt[t].ocrb = (u16::from(self.timer_tempreg) << 8) | u16::from(data),
            0x09 => self.frt[t].icr = (u16::from(self.timer_tempreg) << 8) | u16::from(data),
            _ => {}
        }
        self.timer_renext();
    }

    fn timer_read(&mut self, address: u32) -> u8 {
        let t = (address >> 4).wrapping_sub(1);
        if t > 2 {
            return 0xff;
        }
        let t = t as usize;
        let address = address & 0x0f;
        self.timer_sync();
        match address {
            0x00 => self.frt[t].tcr,
            0x01 => {
                let ret = self.frt[t].tcsr;
                self.frt[t].status_rd |= self.frt[t].tcsr & 0xf0;
                ret
            }
            0x02 => {
                self.timer_tempreg = (self.frt[t].frc & 0xff) as u8;
                (self.frt[t].frc >> 8) as u8
            }
            0x04 => {
                self.timer_tempreg = (self.frt[t].ocra & 0xff) as u8;
                (self.frt[t].ocra >> 8) as u8
            }
            0x06 => {
                self.timer_tempreg = (self.frt[t].ocrb & 0xff) as u8;
                (self.frt[t].ocrb >> 8) as u8
            }
            0x08 => {
                self.timer_tempreg = (self.frt[t].icr & 0xff) as u8;
                (self.frt[t].icr >> 8) as u8
            }
            0x03 | 0x05 | 0x07 | 0x09 => self.timer_tempreg,
            _ => 0xff,
        }
    }

    fn timer2_write(&mut self, address: usize, data: u8) {
        self.timer_sync();
        match address {
            DEV_TMR_TCR => self.timer.tcr = data,
            DEV_TMR_TCSR => {
                self.timer.tcsr &= !0xf;
                self.timer.tcsr |= data & 0xf;
                if data & 0x20 == 0 && self.timer.status_rd & 0x20 != 0 {
                    self.timer.tcsr &= !0x20;
                    self.timer.status_rd &= !0x20;
                    self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_OVI, 0);
                }
                if data & 0x40 == 0 && self.timer.status_rd & 0x40 != 0 {
                    self.timer.tcsr &= !0x40;
                    self.timer.status_rd &= !0x40;
                    self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_CMIA, 0);
                }
                if data & 0x80 == 0 && self.timer.status_rd & 0x80 != 0 {
                    self.timer.tcsr &= !0x80;
                    self.timer.status_rd &= !0x80;
                    self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_CMIB, 0);
                }
            }
            DEV_TMR_TCORA => self.timer.tcora = data,
            DEV_TMR_TCORB => self.timer.tcorb = data,
            DEV_TMR_TCNT => self.timer.tcnt = data,
            _ => {}
        }
        self.timer_renext();
    }

    fn timer_read2(&mut self, address: usize) -> u8 {
        self.timer_sync();
        match address {
            DEV_TMR_TCR => self.timer.tcr,
            DEV_TMR_TCSR => {
                let ret = self.timer.tcsr;
                self.timer.status_rd |= self.timer.tcsr & 0xe0;
                ret
            }
            DEV_TMR_TCORA => self.timer.tcora,
            DEV_TMR_TCORB => self.timer.tcorb,
            DEV_TMR_TCNT => self.timer.tcnt,
            _ => 0xff,
        }
    }

    /// 타이머를 `cycles` 까지 (`TIMER_Clock`). 원본은 타이머 틱(`timer_cycles`)마다 FRT 셋·8비트 타이머를 나눗수 검사로 하나씩
    /// 돌린다. 각 타이머는 자기 상태만 바꾸고 인터럽트 요청은 1 로 세우기만 하므로(이 안에서 읽지 않음), 타이머마다 이번 구간
    /// `[timer_cycles, end)` 안에서 나눗수에 걸리는 틱만 골라 차례로 돌려도 결과가 비트까지 같다 (P6: 빈 검사 18 번/걸음 → 걸리는 틱만).
    fn timer_clock(&mut self, cycles: u64) {
        if self.timer_cycles * 2 >= cycles {
            return;
        }
        // 원본 조건 `timer_cycles * 2 < cycles` 가 처음 거짓이 되는 틱 = ceil(cycles / 2)
        let end = cycles.div_ceil(2);
        self.timer_cycles = end;
        // 사건 틱(`tnext`)이 닿은 타이머만 따라잡음. 나머지는 레지스터를 만질 때 (`timer_sync`) 따라잡음.
        if end > self.next_event {
            for i in 0..4 {
                if end > self.tnext[i] {
                    self.timer_advance(i, end);
                    self.tnext[i] = self.timer_next_of(i);
                }
            }
            self.next_event = self.tnext.iter().copied().min().unwrap_or(u64::MAX);
        }
    }

    /// FRT `i` 한 틱 (원본 `TIMER_Clock` 의 FRT 고리 몸통).
    #[inline]
    fn frt_tick(&mut self, i: usize) {
        let timer = &mut self.frt[i];
        let mut value = u32::from(timer.frc);
        let matcha = u32::from(value == u32::from(timer.ocra));
        let matchb = u32::from(value == u32::from(timer.ocrb));
        if (timer.tcsr & 1) != 0 && matcha != 0 {
            value = 0; // CCLRA
        } else {
            value += 1;
        }
        let of = (value >> 16) & 1;
        value &= 0xffff;
        timer.frc = value as u16;

        // flags
        if of != 0 {
            timer.tcsr |= 0x10;
        }
        if matcha != 0 {
            timer.tcsr |= 0x20;
        }
        if matchb != 0 {
            timer.tcsr |= 0x40;
        }
        self.frt_request(i);
    }

    /// FRT `i` 틱 끝의 인터럽트 요청 (켜진 것 중 플래그가 선 것을 1 로).
    #[inline]
    fn frt_request(&mut self, i: usize) {
        let (tcr, tcsr) = (self.frt[i].tcr, self.frt[i].tcsr);
        if (tcr & 0x10) != 0 && (tcsr & 0x10) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_FOVI + i * 4, 1);
        }
        if (tcr & 0x20) != 0 && (tcsr & 0x20) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_OCIA + i * 4, 1);
        }
        if (tcr & 0x40) != 0 && (tcsr & 0x40) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_FRT0_OCIB + i * 4, 1);
        }
    }

    /// 8비트 타이머 한 틱 (원본 `TIMER_Clock` 의 `timer_step` 몸통).
    #[inline]
    fn timer8_tick(&mut self) {
        let timer = &mut self.timer;
        let mut value = u32::from(timer.tcnt);
        let matcha = u32::from(value == u32::from(timer.tcora));
        let matchb = u32::from(value == u32::from(timer.tcorb));
        if (timer.tcr & 24) == 8 && matcha != 0 {
            value = 0;
        } else if (timer.tcr & 24) == 16 && matchb != 0 {
            value = 0;
        } else {
            value += 1;
        }
        let of = (value >> 8) & 1;
        value &= 0xff;
        timer.tcnt = value as u8;

        // flags
        if of != 0 {
            timer.tcsr |= 0x20;
        }
        if matcha != 0 {
            timer.tcsr |= 0x40;
        }
        if matchb != 0 {
            timer.tcsr |= 0x80;
        }
        self.timer8_request();
    }

    /// 8비트 타이머 틱 끝의 인터럽트 요청.
    #[inline]
    fn timer8_request(&mut self) {
        let (tcr, tcsr) = (self.timer.tcr, self.timer.tcsr);
        if (tcr & 0x20) != 0 && (tcsr & 0x20) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_OVI, 1);
        }
        if (tcr & 0x40) != 0 && (tcsr & 0x40) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_CMIA, 1);
        }
        if (tcr & 0x80) != 0 && (tcsr & 0x80) != 0 {
            self.interrupt_set_request(INTERRUPT_SOURCE_TIMER_CMIB, 1);
        }
    }

    // ------------------------------------------------------------------------------------------ LCD (lcd.c)
    fn lcd_enable_set(&mut self, enable: u32) {
        self.lcd_enable = enable as u8;
    }

    fn lcd_write(&mut self, address: u32, data: u8) {
        if address == 0 {
            if (data & 0xe0) == 0x20 {
                self.lcd_dl = u32::from((data & 0x10) != 0);
                self.lcd_n = u32::from((data & 0x8) != 0);
                self.lcd_f = u32::from((data & 0x4) != 0);
            } else if (data & 0xf8) == 0x8 {
                self.lcd_d = u32::from((data & 0x4) != 0);
                self.lcd_c = u32::from((data & 0x2) != 0);
                self.lcd_b = u32::from((data & 0x1) != 0);
            } else if data == 0x01 {
                self.lcd_dd_ram = 0;
                self.lcd_id = 1;
                self.lcd_data = [0x20; 80];
            } else if data == 0x02 {
                self.lcd_dd_ram = 0;
            } else if (data & 0xfc) == 0x04 {
                self.lcd_id = u32::from((data & 0x2) != 0);
                self.lcd_s = u32::from((data & 0x1) != 0);
            } else if (data & 0xc0) == 0x40 {
                self.lcd_cg_ram = u32::from(data & 0x3f);
                self.lcd_ram_mode = 0;
            } else if (data & 0x80) == 0x80 {
                self.lcd_dd_ram = u32::from(data & 0x7f);
                self.lcd_ram_mode = 1;
            }
        } else if self.lcd_ram_mode == 0 {
            self.lcd_cg[self.lcd_cg_ram as usize] = data & 0x1f;
            if self.lcd_id != 0 {
                self.lcd_cg_ram = self.lcd_cg_ram.wrapping_add(1);
            } else {
                self.lcd_cg_ram = self.lcd_cg_ram.wrapping_sub(1);
            }
            self.lcd_cg_ram &= 0x3f;
        } else {
            if self.lcd_n != 0 {
                if self.lcd_dd_ram & 0x40 != 0 {
                    if (self.lcd_dd_ram & 0x3f) < 40 {
                        self.lcd_data[((self.lcd_dd_ram & 0x3f) + 40) as usize] = data;
                    }
                } else if (self.lcd_dd_ram & 0x3f) < 40 {
                    self.lcd_data[(self.lcd_dd_ram & 0x3f) as usize] = data;
                }
            } else if self.lcd_dd_ram < 80 {
                self.lcd_data[self.lcd_dd_ram as usize] = data;
            }
            if self.lcd_id != 0 {
                self.lcd_dd_ram = self.lcd_dd_ram.wrapping_add(1);
            } else {
                self.lcd_dd_ram = self.lcd_dd_ram.wrapping_sub(1);
            }
            self.lcd_dd_ram &= 0x7f;
        }
    }
}

/// 웨이브 롬 풀기 (`unscramble`): 주소·데이터 비트를 뒤섞은 덤프를 원래 순서로.
/// `[start, end)` 안에서 `t & m == 0` 인 틱 수 (`m + 1` 은 2 의 거듭제곱).
#[inline]
fn ticks_in(start: u64, end: u64, m: u64) -> u64 {
    let first = (start + m) & !m;
    if first >= end {
        0
    } else {
        ((end - 1 - first) >> (m + 1).trailing_zeros()) + 1
    }
}

fn unscramble(src: &[u8], dst: &mut [u8], len: usize) {
    const AA: [i32; 20] = [2, 0, 3, 4, 1, 9, 13, 10, 18, 17, 6, 15, 11, 16, 8, 5, 12, 7, 14, 19];
    const DD: [i32; 8] = [2, 0, 4, 5, 7, 6, 3, 1];
    for i in 0..len {
        let ii = i as i32;
        let mut address = ii & !0xfffff;
        for (j, &a) in AA.iter().enumerate() {
            if ii & (1 << j) != 0 {
                address |= 1 << a;
            }
        }
        let srcdata = src[address as usize];
        let mut data: u8 = 0;
        for (j, &d) in DD.iter().enumerate() {
            if srcdata & (1 << d) != 0 {
                data |= 1 << j;
            }
        }
        dst[i] = data;
    }
}

/// 모든 채널(0~15)에 서스테인 끄기(CC 64 = 0) + 모든 음 끄기(CC 123 = 0): 바이트를 버린 뒤 남을 수 있는 울림 끝내기 (96 바이트)
fn all_notes_off_bytes() -> [u8; 96] {
    let mut o = [0u8; 96];
    for c in 0..16u8 {
        let k = usize::from(c) * 6;
        o[k..k + 6].copy_from_slice(&[0xB0 | c, 0x40, 0x00, 0xB0 | c, 0x7B, 0x00]);
    }
    o
}


// made in Kim.T.W. 수정일 : 2026-12-13
//! CM-32P 보드 — CPU(8x9x)·LP(PCM)·RCC(출력)·서비스 LCD·VCA·MIDI 입출력을 묶는다.
//! gearmulator `88emu` 의 `boards/cm32p.cpp` 이식 (GPL-3.0). 카드 슬롯은 아직 없다 (카드 없이 부팅).
//!
//! 힙이 없다: `Cm32p` 는 약 1.2 MiB 라 호출 쪽이 펌웨어 페이지에 한 번 놓는다 (`new` 는 `const`, 제자리 준비는 [`Cm32p::setup`]).
//! 웨이브 롬 4 MiB(`wave::descramble_bank` 로 푼 것)와 프로그램 롬 64 KiB 는 호출 쪽이 들고 있다가 [`Cm32p::setup`]·[`Cm32p::render_sample`] 에 빌려 준다.
//!
//! 원본과 다른 점 (소리·동작에는 영향 없는 것만):
//! - 장치 창의 시각은 명령 시작 기준이다 (원본 스케줄러는 사건을 정확한 상태 수에 부름).
//! - MIDI 입력 속도 제한은 3125 B/s 로 한 바이트씩 넣는 단순한 줄이다 (원본의 "올 노트 오프 보류 침묵" 은 없음).

use super::lp::Lp;
use super::mcs96::{Host, Mcs96, Pins, Variant};
use super::rcc::Rcc;
use super::vca;

/// 표본 속도
pub const SAMPLE_RATE: u32 = 32_000;
/// CPU 상태 속도 (12 MHz / 3)
pub const CPU_STATE_RATE: u32 = 12_000_000 / 3;
/// 표본 하나 동안의 CPU 상태 수
const STATES_PER_SAMPLE: u64 = (CPU_STATE_RATE / SAMPLE_RATE) as u64;
/// 프로그램 롬 크기
pub const PROGRAM_SIZE: usize = 0x1_0000;
/// 바깥 램 자리 (원본 `RamBase`·`RamSize`)
pub const RAM_BASE: u16 = 0x2100;
/// 바깥 램 크기
pub const RAM_SIZE: u16 = 0x1f00;
/// 펌웨어 부팅이 끝났다고 보는 표본 수 (4 초 — LCD 글자가 뜨고 MIDI 를 받을 수 있게 되는 때보다 넉넉히)
const BOOT_SAMPLES: u32 = 4 * SAMPLE_RATE;
/// MIDI 속도 (바이트/초)
const MIDI_RATE: u32 = 3125;
/// MIDI 입력 줄 크기 (2 의 거듭제곱)
const MIDI_IN: usize = 4096;
/// MIDI 출력 줄 크기 (2 의 거듭제곱)
const MIDI_OUT: usize = 256;

/// 서비스 LCD (HD44780 16×2) — 글자 확인용 최소 흉내: 지우기·홈·주소 지정·글자 쓰기(주소 늘기/줄기)
#[derive(Clone, Debug)]
pub struct Lcd {
    ddram: [u8; 128],
    addr: u8,
    step: i8,
}

impl Lcd {
    pub(crate) const fn new() -> Self {
        Self { ddram: [b' '; 128], addr: 0, step: 1 }
    }

    pub(crate) fn reset(&mut self) {
        *self = Self::new();
    }

    pub(crate) fn write(&mut self, data: bool, v: u8) {
        if data {
            self.ddram[usize::from(self.addr & 0x7f)] = v;
            self.addr = self.addr.wrapping_add_signed(self.step) & 0x7f;
        } else if v == 1 {
            self.ddram = [b' '; 128];
            self.addr = 0;
            self.step = 1;
        } else if v & 0xfe == 2 {
            self.addr = 0;
        } else if v & 0xfc == 4 {
            self.step = if v & 2 != 0 { 1 } else { -1 };
        } else if v & 0x80 != 0 {
            self.addr = v & 0x7f;
        }
    }

    /// 화면 글자 메모리 128 바이트 (SC-88 은 25 칸을 직접 읽는다)
    pub fn ddram(&self) -> &[u8; 128] {
        &self.ddram
    }

    /// 줄(0 또는 1)의 16 글자
    pub fn line(&self, row: usize) -> [u8; 16] {
        let base = if row == 0 { 0 } else { 0x40 };
        let mut o = [b' '; 16];
        for (i, c) in o.iter_mut().enumerate() {
            *c = self.ddram[base + i];
        }
        o
    }
}

/// 바이트 고리 줄
#[derive(Clone, Debug)]
struct Fifo<const N: usize> {
    buf: [u8; N],
    r: usize,
    w: usize,
}

impl<const N: usize> Fifo<N> {
    const fn new() -> Self {
        Self { buf: [0; N], r: 0, w: 0 }
    }

    fn clear(&mut self) {
        self.r = 0;
        self.w = 0;
    }

    fn push(&mut self, b: u8) -> bool {
        if self.w.wrapping_sub(self.r) >= N {
            return false;
        }
        self.buf[self.w & (N - 1)] = b;
        self.w = self.w.wrapping_add(1);
        true
    }

    fn pop(&mut self) -> Option<u8> {
        if self.r == self.w {
            return None;
        }
        let b = self.buf[self.r & (N - 1)];
        self.r = self.r.wrapping_add(1);
        Some(b)
    }
}

/// CPU 버스에 붙은 장치들 ([`Host`] 를 구현) — 한 번 달릴 때마다 `Cm32p` 의 칸을 빌려 만든다
struct Bus<'a> {
    lp: &'a mut Lp,
    rcc: &'a mut Rcc,
    lcd: &'a mut Lcd,
    waves: &'a [u8],
    out: &'a mut Fifo<MIDI_OUT>,
    /// LCD 가 다시 준비되는 때 (CPU 상태 수), 없으면 `u64::MAX`
    ready_due: &'a mut u64,
    now: u64,
    pins: Pins,
}

impl Bus<'_> {
    fn lp_pins(&mut self) {
        let rearm = self.lp.take_irq_rearm();
        self.pins.ext0 = Some((rearm, self.lp.irq_level()));
    }
}

impl Host for Bus<'_> {
    fn read8(&mut self, a: u16) -> u8 {
        match a {
            0x1080..=0x10ff => self.rcc.read(a),
            0x1100 => u8::from(*self.ready_due != u64::MAX),
            0x1400..=0x141f => {
                let v = self.lp.read(a as u8, self.waves);
                self.lp_pins();
                v
            }
            _ => 0xff,
        }
    }

    fn write8(&mut self, a: u16, v: u8) {
        match a {
            0x1080..=0x10ff => self.rcc.write(a, v),
            0x1100 | 0x1102 => {
                let data = a == 0x1102;
                self.lcd.write(data, v);
                // IC8 의 LCD INT 가 HSI0 로 간다: 쓰면 내리고, 컨트롤러가 끝날 때쯤 올린다 (실행 시간은 어림 — 게이트 어레이 지연은 안 잼)
                self.pins.hsi0 = Some(false);
                let us: u64 = if !data && (v == 1 || v & 0xfe == 2) { 1640 } else { 40 };
                *self.ready_due = self.now + u64::from(CPU_STATE_RATE / 1_000_000) * us;
            }
            0x1400..=0x141f => {
                self.lp.write(a as u8, v);
                self.lp_pins();
            }
            _ => {}
        }
    }

    fn serial_tx(&mut self, byte: u8) {
        let _ = self.out.push(byte);
    }

    fn device_time(&mut self, now: u64) {
        self.now = now;
    }

    fn take_pins(&mut self) -> Pins {
        core::mem::replace(&mut self.pins, Pins::NONE)
    }
}

/// CM-32P 보드 한 장
pub struct Cm32p {
    cpu: Mcs96,
    lp: Lp,
    rcc: Rcc,
    lcd: Lcd,
    midi_in: Fifo<MIDI_IN>,
    midi_out: Fifo<MIDI_OUT>,
    /// 표본 하나마다 MIDI_RATE 만큼 쌓아 SAMPLE_RATE 가 되면 한 바이트를 CPU 로 보낸다
    midi_acc: u32,
    ready_due: u64,
    /// 리셋 뒤 만든 표본 수 (부팅이 끝났는지 — 끝나기 전에는 쉬는 것으로 치지 않음)
    rendered: u32,
    cycle_target: u64,
    vca_control: f32,
    valid: bool,
    /// 32 kHz → 48 kHz 변환 ([`Cm32p::render_48k`] — MT-32 가 48 kHz 로 나올 때 같은 속도로 더하려고)
    rs: crate::resample::Resampler,
    rs_frac: u32,
}

/// 48 kHz 표본 하나마다 32 kHz 표본이 나아가는 양 (16.16)
const STEP_48K: u32 = ((SAMPLE_RATE as u64) << 16) as u32 / 48_000;

impl Default for Cm32p {
    fn default() -> Self {
        Self::new()
    }
}

impl Cm32p {
    /// 빈 보드 (프로그램 롬 없음). 쓰기 전에 [`Cm32p::setup`] 을 부른다.
    pub const fn new() -> Self {
        Self {
            cpu: Mcs96::new(Variant::I8x9x),
            lp: Lp::new(),
            rcc: Rcc::new(),
            lcd: Lcd::new(),
            midi_in: Fifo::new(),
            midi_out: Fifo::new(),
            midi_acc: 0,
            ready_due: u64::MAX,
            rendered: 0,
            cycle_target: 0,
            vca_control: 0.0,
            valid: false,
            rs: crate::resample::Resampler::new(),
            rs_frac: 0,
        }
    }

    /// 프로그램 롬(64 KiB)을 올리고 버스를 짠 뒤 리셋한다. 크기가 틀리면 `false`.
    pub fn setup(&mut self, program: &[u8]) -> bool {
        if program.len() != PROGRAM_SIZE {
            return false;
        }
        self.cpu.init(Variant::I8x9x);
        self.cpu.load(0, program);
        self.cpu.map_rom(0x2000, 0x100);
        self.cpu.map_ram(RAM_BASE, u32::from(RAM_SIZE));
        self.cpu.map_rom(0x4000, 0xc000);
        self.cpu.map_device(0x1080, 0x80);
        self.cpu.map_device(0x1100, 0x80);
        self.cpu.map_device(0x1300, 0x80);
        self.cpu.map_device(0x1400, 0x100);
        self.valid = true;
        self.reset();
        true
    }

    /// 롬이 올라가 있나
    pub fn is_valid(&self) -> bool {
        self.valid
    }

    /// 전원을 다시 넣은 상태로
    pub fn reset(&mut self) {
        if !self.valid {
            return;
        }
        self.ready_due = u64::MAX;
        self.cpu.ram_slice_mut(RAM_BASE, u32::from(RAM_SIZE)).fill(0);
        self.lp.reset();
        self.rcc.reset();
        // C89 는 방전된 채 시작: 펌웨어가 PWM 을 내리면 서서히 커진다
        self.vca_control = 0.0;
        self.lcd.reset();
        self.midi_in.clear();
        self.midi_out.clear();
        self.midi_acc = 0;
        self.rendered = 0;
        self.rs.design(SAMPLE_RATE);
        self.rs_frac = 0;
        self.cpu.reset();
        // 서비스 스위치는 놓은 상태. 카드 감지선 P0.4 (= 아날로그 ACH4) 는 카드가 있으면 높다 — 카드 없음
        self.cpu.set_port_input(0, 0xc0);
        self.cpu.set_analog_input(4, 0);
        self.cpu.set_port_input(1, 0xff);
        self.cpu.set_port_input(2, 0xff);
        self.cpu.set_analog_input(7, 0);
        self.cycle_target = self.cpu.now();
    }

    /// 보드의 MIDI IN 으로 한 바이트 (3125 B/s 로 CPU 에 들어감). 줄이 가득 차면 버림
    pub fn midi_in(&mut self, b: u8) -> bool {
        self.midi_in.push(b)
    }

    /// 보드가 MIDI OUT 으로 내보낸 바이트 하나 (없으면 `None`)
    pub fn midi_out(&mut self) -> Option<u8> {
        self.midi_out.pop()
    }

    /// 서비스 LCD
    pub fn lcd(&self) -> &Lcd {
        &self.lcd
    }

    /// 앞면 MIDI MESSAGE 등 (낮을 때 켜짐): HSO.3 이 0 이면 `1`
    pub fn leds(&self) -> u8 {
        u8::from(self.valid && self.cpu.hso_output() & 0x08 == 0)
    }

    /// 바깥 램 한 바이트 (시험·진단용)
    pub fn ram_byte(&self, addr: u16) -> u8 {
        self.cpu.mem()[usize::from(addr)]
    }

    fn run_to(&mut self, target: u64, waves: &[u8]) {
        while self.cpu.now() < target {
            let now = self.cpu.now();
            if self.ready_due <= now {
                self.ready_due = u64::MAX;
                self.cpu.set_hsi_input(0, true);
                continue;
            }
            let end = target.min(self.ready_due);
            let mut bus = Bus {
                lp: &mut self.lp,
                rcc: &mut self.rcc,
                lcd: &mut self.lcd,
                waves,
                out: &mut self.midi_out,
                ready_due: &mut self.ready_due,
                now,
                pins: Pins::NONE,
            };
            self.cpu.run(end - now, &mut bus);
        }
    }

    /// 48 kHz 표본 하나 (16비트 범위): 필요한 만큼 32 kHz 표본을 만들어 변환기로 바꾼다.
    /// MT-32 가 48 kHz 로 나올 때 CM-64 의 PCM 쪽을 같은 속도로 더하는 길 (2026-12-13 점검 3번: 48 kHz 마다 32 kHz 표본 하나씩 → 1.5 배 빠르던 것)
    pub fn render_48k(&mut self, waves: &[u8]) -> (i32, i32) {
        self.rs_frac = self.rs_frac.wrapping_add(STEP_48K);
        while self.rs_frac >= 0x10000 {
            self.rs_frac -= 0x10000;
            let (l, r) = self.render_sample(waves);
            self.rs.push(l >> 8, r >> 8);
        }
        self.rs.out(self.rs_frac)
    }

    /// 32 kHz 표본 하나 (왼쪽, 오른쪽 — 24비트 꽉 찬 값). `waves` 는 풀어 둔 웨이브 공간 4 MiB ([`super::wave`]).
    pub fn render_sample(&mut self, waves: &[u8]) -> (i32, i32) {
        if !self.valid {
            return (0, 0);
        }
        self.midi_acc += MIDI_RATE;
        if self.midi_acc >= SAMPLE_RATE {
            if let Some(b) = self.midi_in.pop() {
                self.midi_acc -= SAMPLE_RATE;
                self.cpu.receive_serial(b);
            } else {
                self.midi_acc = SAMPLE_RATE; // 쉬는 동안 모으지 않음 (줄이 비었을 때 한꺼번에 쏟지 않도록)
            }
        }
        self.rendered = self.rendered.saturating_add(1);
        self.cycle_target += STATES_PER_SAMPLE;
        self.run_to(self.cycle_target, waves);
        let voices = self.lp.render_sample(waves);
        let rearm = self.lp.take_irq_rearm();
        if rearm {
            self.cpu.set_external_interrupt_input(0, false);
        }
        self.cpu.set_external_interrupt_input(0, self.lp.irq_level());
        let Some(frame) = self.rcc.process_frame(voices) else {
            return (0, 0);
        };
        // 슬롯 2 가 왼쪽, 슬롯 0 이 오른쪽 (펌웨어 시험 모드가 "PCM OUT L" 을 슬롯 2 에 틂)
        let duty = self.cpu.pwm_duty();
        let gain = vca::process(&mut self.vca_control, duty, vca::PCM_OFFSET_COUNTS);
        let scale = |w: i32| ((w as f32 * gain) as i32) * 256;
        (scale(frame.serial_load_words[2]), scale(frame.serial_load_words[0]))
    }
}

impl Cm32p {
    /// PCM 칩 (진단·시험용)
    pub fn lp(&self) -> &Lp {
        &self.lp
    }
}

impl core::fmt::Debug for Cm32p {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Cm32p").field("valid", &self.valid).finish_non_exhaustive()
    }
}

impl Cm32p {
    /// 쉬는 중인가: MIDI 줄이 비었고 울리는 목소리가 없다 (이때는 렌더를 건너뛰어도 소리가 안 달라진다)
    pub fn is_idle(&self) -> bool {
        self.rendered >= BOOT_SAMPLES && self.midi_in.r == self.midi_in.w && self.lp.active_voice_count() == 0
    }
}

// made in Kim.T.W. 수정일 : 2026-12-16
//! MT-32 · CM-32L 의 Boss 리버브 게이트 어레이 (HG61H20R36F / BOS-007). gearmulator `custom_chips/mt32reverb` 이식.
//!
//! CPU 가 아니라 순서가 정해진 지연 기계다. 마이크로코드 롬에 모드/레벨/시간마다 256 바이트 프로그램이 있고,
//! 프로그램 하나는 4 바이트 × 64 단계다. 단계마다 할 일은 그 4 바이트가 모두 정한다.
//!
//! 원저작자 고지 (원본 mt32reverb): Copyright (C) 2013, 2014 Sergey V. Mikayev.
//! GNU Lesser General Public License 2.1 또는 그 뒤 판.
//!
//! 원본과 다른 점: JIT 는 옮기지 않고 기준 해석기만 쓴다(프레임당 64 단계라 가볍다). 롬은 부를 때 빌려 받는다.

const RAM_SIZE: usize = 0x4000;
const RAM_MASK: u32 = RAM_SIZE as u32 - 1;
const PROGRAM_BYTES: usize = 0x100;
const STEP_COUNT: usize = 64;
/// 이 단계 앞에서 누산기가 오른쪽 / 왼쪽 출력으로 잡힌다
const OUT_RIGHT_STEP: usize = 0xbc / 4;
const OUT_LEFT_STEP: usize = 0xe0 / 4;
/// 이보다 앞 단계는 오른쪽 입력을, 뒤는 왼쪽 입력을 적는다
const INPUT_SPLIT: usize = 0x80 / 4;

/// 리버브 칩
pub struct Reverb {
    ram: [i16; RAM_SIZE],
    position: u32,
    accumulator: i16,
    shifter: i16,
    carry: i16,
    saw_bits: u8,
    out_left: i16,
    out_right: i16,
    rom_base: usize,
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

/// 반 단계: 누산기를 지우거나 (톱니 선택이 마스크에 있으면) 밀기-더하기, 그다음 시프터를 밀거나 새로 싣는다
#[inline]
fn half(acc: &mut i16, shifter: &mut i16, carry: &mut i16, saw: u8, control: u8, mask: u8, loaded: i16) {
    if control & 0x10 == 0 {
        *acc = 0;
    } else if mask & saw != 0 {
        let mut sum = (i32::from(*acc) + i32::from(*shifter) + i32::from(*carry)).clamp(-0x8000, 0x7fff);
        if control & 8 != 0 {
            sum = !sum;
        }
        *acc = sum as i16;
    }
    let lsb = *shifter & 1;
    *shifter = if control & 4 == 0 { loaded } else { *shifter >> 1 };
    *carry = if *shifter < 0 { lsb } else { 0 };
}

impl Reverb {
    /// 새 칩
    pub const fn new() -> Self {
        Self {
            ram: [0; RAM_SIZE],
            position: 0,
            accumulator: 0,
            shifter: 0,
            carry: 0,
            saw_bits: 0,
            out_left: 0,
            out_right: 0,
            rom_base: 0,
        }
    }

    /// 쓸 수 있는 롬 크기인가
    pub fn rom_ok(rom: &[u8]) -> bool {
        rom.len() == 0x4000 || rom.len() == 0x8000
    }

    /// 리셋
    pub fn reset(&mut self) {
        self.ram.fill(0);
        self.position = 0;
        self.accumulator = 0;
        self.shifter = 0;
        self.carry = 0;
        self.out_left = 0;
        self.out_right = 0;
        self.saw_bits = 0;
        self.rom_base = 0;
    }

    /// 모드 · 시간 · 레벨 (보드의 세 선)
    pub fn set_parameters(&mut self, rom: &[u8], mode: u32, time: u32, level: u32) {
        let mode = mode & if rom.len() == 0x8000 { 7 } else { 3 };
        let base = ((mode << 12) | ((level & 7) << 9) | ((time & 4) << 6)) as usize;
        if base >= rom.len() {
            self.rom_base = 0;
            self.saw_bits = 0;
        } else {
            self.rom_base = base;
            self.saw_bits = 1 << (time & 3);
        }
    }

    /// 표본 한 벌: 16 비트 (왼, 오) 를 받아 잔향 (왼, 오) 를 준다
    pub fn render_frame(&mut self, rom: &[u8], input: (i32, i32)) -> (i32, i32) {
        if !Self::rom_ok(rom) {
            return (0, 0);
        }
        let Some(program) = rom.get(self.rom_base..self.rom_base + PROGRAM_BYTES) else {
            return (0, 0);
        };
        let left = (input.0.clamp(-32768, 32767) >> 1) as i16;
        let right = (input.1.clamp(-32768, 32767) >> 1) as i16;
        let (mut acc, mut shifter, mut carry) = (self.accumulator, self.shifter, self.carry);
        let saw = self.saw_bits;
        for (step, b) in program.as_chunks::<4>().0.iter().enumerate().take(STEP_COUNT) {
            if step == OUT_RIGHT_STEP {
                self.out_right = acc;
            } else if step == OUT_LEFT_STEP {
                self.out_left = acc;
            }
            let offset = (u32::from(b[0]) | (u32::from(b[2]) << 8)) & RAM_MASK;
            let mask0 = ((b[1] >> 4) & 0x0e) | (b[2] >> 7);
            let mask1 = ((b[3] >> 4) & 0x0e) | ((b[2] >> 6) & 1);
            let address = ((self.position + offset) & RAM_MASK) as usize;
            if b[1] & 2 == 0 {
                let input = if step < INPUT_SPLIT { right } else { left };
                self.ram[address] = if b[1] & 1 != 0 { input } else { acc };
            }
            let loaded = self.ram[address];
            half(&mut acc, &mut shifter, &mut carry, saw, b[1], mask0, loaded);
            half(&mut acc, &mut shifter, &mut carry, saw, b[3], mask1, loaded);
        }
        self.position = (self.position + 1) & RAM_MASK;
        self.accumulator = acc;
        self.shifter = shifter;
        self.carry = carry;
        (i32::from(self.out_left), i32::from(self.out_right))
    }
}

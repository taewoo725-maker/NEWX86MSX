// made in Kim.T.W. 수정일 : 2026-12-13
//! HG62E33B08F — MV-30 의 CPU 게이트 어레이 (히타치). gearmulator `ronaldo/custom_chips/hg62e33b08f` 이식 (GPL-3.0).
//!
//! 세 가지를 맡는다.
//! - 메모리 지도: CPU 의 64 KiB 는 16 KiB 창 네 개. 창마다 명령 읽기용·데이터용 뱅크 레지스터가 따로 있다
//!   (물리 주소 = 뱅크 × 0x400 + 창 안 주소). 켜면 모든 창이 0x780 (부트 롬).
//! - 인터럽트: 수준 입력 8 개가 INT 한 줄(CPU 의 EXTINT1)을 나눠 쓴다. CPU 가 EXTINT1 벡터(0x203A)를 읽을 때
//!   지금 받는 원천 번호를 낱말의 2~4 비트에 넣어 준다 (그 읽기가 그 원천의 받음 확인). 4 번은 DMA 끝.
//! - DMA: 바이트 수·24비트 주소·제어 바이트 (제어를 쓰면 시작). 보드가 바이트를 옮기고 한 바이트마다 [`Gate::dma_step`].
//!
//! 레지스터 (CPU 0x0100 기준): 00-07 명령 뱅크 · 08-0F 데이터 뱅크 · 14 직렬 상태(1번 비트 = 송신 준비) · 15 인터럽트 마스크 ·
//! 18 DMA 수 · 1A DMA 주소 아래 · 1C DMA 주소 위 · 1D DMA 제어 (읽으면 끝 인터럽트 확인).
//!
//! 원본의 콜백 대신: 명령 뱅크가 바뀌면 `banks_dirty`, INT 줄이 올라간 적 있으면 `line_rose` 를 세운다. 보드가 가져간다.

/// 레지스터 시작 (CPU 주소)
pub const REGISTER_BASE: u16 = 0x0100;
/// 레지스터 수
pub const REGISTER_COUNT: u16 = 0x20;
/// EXTINT1 벡터 자리
pub const EXTINT1_VECTOR: u16 = 0x203a;
/// 부트 롬 뱅크
pub const BOOT_BANK: u16 = 0x780;
/// 뱅크 한 칸 (1 KiB)
pub const BANK_UNIT: u32 = 0x400;
/// 창 크기 (16 KiB)
pub const WINDOW_SIZE: u32 = 0x4000;
/// DMA 끝 인터럽트 원천
pub const DMA_SOURCE: u32 = 4;

const REG_SERIAL_STATUS: usize = 0x14;
const REG_IRQ_MASK: usize = 0x15;
const REG_DMA_COUNT: usize = 0x18;
const REG_DMA_ADDRESS_LOW: usize = 0x1a;
const REG_DMA_ADDRESS_HIGH: usize = 0x1c;
const REG_DMA_CONTROL: usize = 0x1d;
const SERIAL_TX_READY: u8 = 0x02;

/// 게이트 어레이 한 개
#[derive(Clone, Debug)]
pub struct Gate {
    regs: [u8; REGISTER_COUNT as usize],
    sources: u8,
    acknowledged: u8,
    irq: bool,
    dma_active: bool,
    dma_address: u32,
    dma_count: u16,
    dma_control: u8,
    /// 명령 창 뱅크가 바뀜 (보드가 CPU 에 알리고 지운다)
    pub banks_dirty: bool,
    /// INT 줄이 올라간 적 있음 (보드가 가져간다)
    pub line_rose: bool,
    /// INT 줄이 바뀐 적 있음
    pub line_changed: bool,
}

impl Default for Gate {
    fn default() -> Self {
        Self::new()
    }
}

impl Gate {
    pub const fn new() -> Self {
        let mut regs = [0u8; REGISTER_COUNT as usize];
        let mut w = 0;
        while w < 8 {
            regs[w * 2] = BOOT_BANK as u8;
            regs[w * 2 + 1] = (BOOT_BANK >> 8) as u8;
            w += 1;
        }
        Self {
            regs,
            sources: 0,
            acknowledged: 0,
            irq: false,
            dma_active: false,
            dma_address: 0,
            dma_count: 0,
            dma_control: 0,
            banks_dirty: true,
            line_rose: false,
            line_changed: true,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    #[inline]
    fn word(&self, reg: usize) -> u16 {
        let r = reg & 0x1e;
        u16::from(self.regs[r]) | (u16::from(self.regs[r + 1]) << 8)
    }

    fn set_word(&mut self, reg: usize, v: u16) {
        let r = reg & 0x1e;
        self.regs[r] = v as u8;
        self.regs[r + 1] = (v >> 8) as u8;
    }

    /// 창 `window` 의 뱅크: 0-3 명령, 4-7 데이터
    #[inline]
    pub fn bank(&self, window: usize) -> u16 {
        self.word((window & 7) * 2)
    }

    /// 명령 창 네 개의 뱅크
    pub fn code_banks(&self) -> [u16; 4] {
        [self.bank(0), self.bank(1), self.bank(2), self.bank(3)]
    }

    /// CPU 주소 → 물리 주소
    #[inline]
    pub fn physical(&self, address: u16, fetch: bool) -> u32 {
        let w = usize::from(address >> 14) + if fetch { 0 } else { 4 };
        u32::from(self.bank(w)) * BANK_UNIT + (u32::from(address) & (WINDOW_SIZE - 1))
    }

    /// 부작용 없이 읽기
    pub fn peek(&self, reg: u8) -> u8 {
        let r = usize::from(reg) & (REGISTER_COUNT as usize - 1);
        if r == REG_SERIAL_STATUS { self.regs[r] | SERIAL_TX_READY } else { self.regs[r] }
    }

    /// CPU 읽기 (DMA 제어를 읽으면 끝 인터럽트 확인)
    pub fn read(&mut self, reg: u8) -> u8 {
        let r = usize::from(reg) & (REGISTER_COUNT as usize - 1);
        let v = self.peek(reg);
        if r == REG_DMA_CONTROL {
            self.set_source(DMA_SOURCE, false);
        }
        v
    }

    /// CPU 쓰기
    pub fn write(&mut self, reg: u8, value: u8) {
        let r = usize::from(reg) & (REGISTER_COUNT as usize - 1);
        self.regs[r] = value;
        if r < 0x10 {
            // 뱅크 레지스터는 바이트로도 낱말로도 쓰인다
            if r >> 1 < 4 {
                self.banks_dirty = true;
            }
            return;
        }
        match r {
            REG_IRQ_MASK => self.update_irq(),
            REG_DMA_CONTROL => {
                // 수와 주소를 먼저 쓰고 이 바이트가 시작시킨다
                self.dma_count = self.word(REG_DMA_COUNT);
                self.dma_address = u32::from(self.word(REG_DMA_ADDRESS_LOW)) | (u32::from(self.regs[REG_DMA_ADDRESS_HIGH]) << 16);
                self.dma_control = value;
                self.dma_active = self.dma_count != 0;
                self.set_source(DMA_SOURCE, false);
            }
            _ => {}
        }
    }

    pub fn dma_active(&self) -> bool {
        self.dma_active
    }

    /// 장치 → 메모리 방향인가
    pub fn dma_to_memory(&self) -> bool {
        self.dma_control & 0x02 != 0
    }

    pub fn dma_address(&self) -> u32 {
        self.dma_address
    }

    /// 한 바이트 옮김. 마지막 바이트였으면 `true` (보드가 장치에 TC 를 준다)
    pub fn dma_step(&mut self) -> bool {
        if !self.dma_active {
            return false;
        }
        self.dma_address = self.dma_address.wrapping_add(1);
        self.dma_count = self.dma_count.wrapping_sub(1);
        self.set_word(REG_DMA_COUNT, self.dma_count);
        self.set_word(REG_DMA_ADDRESS_LOW, self.dma_address as u16);
        self.regs[REG_DMA_ADDRESS_HIGH] = (self.dma_address >> 16) as u8;
        if self.dma_count != 0 {
            return false;
        }
        self.dma_active = false;
        self.set_source(DMA_SOURCE, true);
        true
    }

    /// 바깥에서 끝냄 (펌웨어 자신의 TC 선)
    pub fn dma_stop(&mut self) {
        self.dma_active = false;
    }

    /// 인터럽트 원천 `source` 의 수준
    pub fn set_source(&mut self, source: u32, level: bool) {
        if source >= 8 {
            return;
        }
        let bit = 1u8 << source;
        let s = if level { self.sources | bit } else { self.sources & !bit };
        if s == self.sources {
            return;
        }
        self.sources = s;
        self.update_irq();
    }

    pub fn irq(&self) -> bool {
        self.irq
    }

    fn pending(&self) -> u8 {
        self.sources & self.regs[REG_IRQ_MASK] & !self.acknowledged
    }

    fn update_irq(&mut self) {
        // 확인받은 원천은 입력이 내려갈 때까지 조용하다
        self.acknowledged &= self.sources & self.regs[REG_IRQ_MASK];
        let p = self.pending() != 0;
        self.set_line(p);
    }

    fn set_line(&mut self, level: bool) {
        if self.irq == level {
            return;
        }
        self.irq = level;
        self.line_changed = true;
        if level {
            self.line_rose = true;
        }
    }

    /// CPU 가 EXTINT1 벡터 낱말을 읽음: 원천 번호를 2~4 비트에 넣고 그 원천을 확인한다 (INT 가 낮으면 그대로)
    pub fn vector(&mut self, table_word: u16) -> u16 {
        let requests = self.pending();
        if !self.irq || requests == 0 {
            return table_word;
        }
        let source = requests.trailing_zeros();
        self.acknowledged |= 1 << source;
        // EXTINT1 은 모서리를 받는다: 줄을 내렸다가 다른 원천이 기다리면 다시 올린다
        self.set_line(false);
        self.update_irq();
        (table_word & !0x1c) | ((source as u16) << 2)
    }
}


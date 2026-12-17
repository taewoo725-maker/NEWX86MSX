// made in Kim.T.W. 수정일 : 2026-12-07
//! Realtek RTL8822CE(rtw88) 하드웨어 접근: 레지스터·DMA 메모리·시계를 [`Bus`] 특성 뒤에 숨긴다(9.0.23 `uefi/rtwdet.c` 의 `R8/R16/R32`·`us()`·`rtwshim.h` 에 해당).
//! 호스트 시험에서는 가짜 칩이, UEFI 에서는 `io-boot` 의 실제 MMIO(BAR2)·DMA 가 이 특성을 구현한다. [`RegIo`] 는 Bus 위에 얹는 레지스터 보조 함수
//! (비트 마스크 읽기·쓰기, RF 레지스터 접근, 준비 기다리기) — C 의 `rtw_write32_mask`·`rtw_read_rf`·`check_hw_ready` 와 같은 동작이다.

use crate::dev::LogSink;

/// 칩에 붙는 버스 (BAR2 레지스터 + 장치와 같이 쓰는 DMA 메모리 + 시계)
pub trait Bus: LogSink {
    /// 레지스터 읽기·쓰기 (BAR2 + `off`, 8·16·32 비트 각각 한 번의 접근)
    fn r8(&mut self, off: u32) -> u8;
    fn r16(&mut self, off: u32) -> u16;
    fn r32(&mut self, off: u32) -> u32;
    fn w8(&mut self, off: u32, v: u8);
    fn w16(&mut self, off: u32, v: u16);
    fn w32(&mut self, off: u32, v: u32);
    /// DMA 영역(4 GiB 아래, 장치와 같이 쓰는 메모리) 안 `off` 에서 읽기·쓰기. 장치가 바꾸는 메모리라 매번 실제로 읽고 쓴다.
    fn dma_read(&mut self, off: usize, out: &mut [u8]);
    fn dma_write(&mut self, off: usize, data: &[u8]);
    /// DMA 영역 안 `off` 의 장치 주소(32비트)
    fn dma_addr(&self, off: usize) -> u32;
    fn dma_size(&self) -> usize;
    /// 단조 증가 ms 시계
    fn ms(&mut self) -> u32;
    /// 마이크로초 기다림(짧은 레지스터 간격용 — 길어야 수 ms)
    fn delay_us(&mut self, us: u32);
    /// 메모리 울타리(DMA 쓰기가 장치에 보이게)
    fn fence(&mut self) {}
}

/// RF 레지스터 전체 마스크(20비트)
pub const RFREG_MASK: u32 = 0xfffff;

/// 마스크의 가장 낮은 켜진 비트 번호 (C 의 `shim_ffs`)
pub const fn ffs(mask: u32) -> u32 {
    mask.trailing_zeros()
}

/// 레지스터 보조 함수 (모든 [`Bus`] 가 자동으로 가진다)
pub trait RegIo: Bus {
    fn set8(&mut self, a: u32, b: u8) {
        let v = self.r8(a) | b;
        self.w8(a, v);
    }
    fn clr8(&mut self, a: u32, b: u8) {
        let v = self.r8(a) & !b;
        self.w8(a, v);
    }
    /// `rtw_write8_mask`
    fn mask8(&mut self, a: u32, mask: u32, v: u32) {
        let o = u32::from(self.r8(a));
        self.w8(a, ((o & !mask) | ((v << ffs(mask)) & mask)) as u8);
    }
    fn set16(&mut self, a: u32, b: u16) {
        let v = self.r16(a) | b;
        self.w16(a, v);
    }
    fn clr16(&mut self, a: u32, b: u16) {
        let v = self.r16(a) & !b;
        self.w16(a, v);
    }
    fn set32(&mut self, a: u32, b: u32) {
        let v = self.r32(a) | b;
        self.w32(a, v);
    }
    fn clr32(&mut self, a: u32, b: u32) {
        let v = self.r32(a) & !b;
        self.w32(a, v);
    }
    /// `rtw_write32_mask`: `v` 는 마스크 위치로 밀어서 넣는다
    fn mask32(&mut self, a: u32, mask: u32, v: u32) {
        let o = self.r32(a);
        self.w32(a, (o & !mask) | (v.wrapping_shl(ffs(mask)) & mask));
    }
    /// `rtw_read32_mask`
    fn get32(&mut self, a: u32, mask: u32) -> u32 {
        (self.r32(a) & mask) >> ffs(mask)
    }
    /// `rtw_read_rf` (8822C: 직접 접근 기준 주소 경로 A 0x3C00, B 0x4C00)
    fn rf_read(&mut self, path: u8, addr: u32, mask: u32) -> u32 {
        let base = if path != 0 { 0x4C00 } else { 0x3C00 };
        self.get32(base + ((addr & 0xff) << 2), mask & RFREG_MASK)
    }
    /// `rtw_write_rf` (8822C): 주소 0 이 아니면 직접 쓰기, 주소 0 은 SIPI(0x1808/0x4108)
    fn rf_write(&mut self, path: u8, addr: u32, mask: u32, data: u32) {
        let addr = addr & 0xff;
        let mask = mask & RFREG_MASK;
        let base = if path != 0 { 0x4C00 } else { 0x3C00 };
        if addr != 0 {
            self.mask32(base + (addr << 2), mask, data);
            self.delay_us(1);
            return;
        }
        let mut data = data;
        if mask != RFREG_MASK {
            let o = self.rf_read(path, addr, RFREG_MASK);
            data = (o & !mask) | (data << ffs(mask));
        }
        let sipi = if path != 0 { 0x4108 } else { 0x1808 };
        self.w32(sipi, ((addr << 20) | (data & 0xfffff)) & 0x0fff_ffff);
        self.delay_us(13);
    }
    /// 리눅스 `check_hw_ready`: 50 µs 간격으로 최대 50 ms, 마스크 읽기 값이 `target` 이 될 때까지
    fn check_hw_ready(&mut self, addr: u32, mask: u32, target: u32) -> bool {
        for _ in 0..1000 {
            if self.get32(addr, mask) == target {
                return true;
            }
            self.delay_us(50);
        }
        self.get32(addr, mask) == target
    }
    /// 32비트 레지스터가 `(값 & mask) == want` 가 될 때까지 10 µs 간격으로 최대 `max_us` (C 의 `pollm`)
    fn poll32(&mut self, off: u32, mask: u32, want: u32, max_us: u32) -> bool {
        for _ in 0..max_us / 10 {
            if self.r32(off) & mask == want {
                return true;
            }
            self.delay_us(10);
        }
        false
    }
}

impl<T: Bus + ?Sized> RegIo for T {}

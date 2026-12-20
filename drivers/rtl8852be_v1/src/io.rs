// made in Kim.T.W. 수정일 : 2026-12-19
//! 칩 하드웨어 접근: 레지스터·DMA 메모리·시계를 [`Bus`] 특성 뒤에 숨긴다. 호스트 시험에서는 가짜 칩이, UEFI 에서는 호스트 함수 표([`crate::abi`])가 구현한다.
//! [`RegIo`] 는 Bus 위의 보조 함수 — 리눅스 `rtw89_write32_set/clr/mask`, `read_poll_timeout` 에 해당한다.

/// 단계 로그를 받는 곳 (시험판 전용 — 제품판은 [`crate::dnote!`] 가 아무것도 만들지 않는다)
pub trait LogSink {
    fn line(&mut self, a: core::fmt::Arguments<'_>);
}

/// `dnote!` 가 쓰는 보조: 인자를 먼저 계산한 뒤 로그 곳을 빌리게 순서를 바꾼 호출
#[cfg(any(feature = "diag", test))]
pub fn emit(a: core::fmt::Arguments<'_>, log: &mut impl LogSink) {
    log.line(a);
}

/// 칩에 붙는 버스 (BAR2 레지스터 + 장치와 같이 쓰는 DMA 메모리 + 시계)
pub trait Bus: LogSink {
    fn r8(&mut self, off: u32) -> u8;
    fn r16(&mut self, off: u32) -> u16;
    fn r32(&mut self, off: u32) -> u32;
    fn w8(&mut self, off: u32, v: u8);
    fn w16(&mut self, off: u32, v: u16);
    fn w32(&mut self, off: u32, v: u32);
    /// DMA 영역 안 `off` 에서 읽기·쓰기 (장치가 바꾸는 메모리라 매번 실제로)
    fn dma_read(&mut self, off: usize, out: &mut [u8]);
    fn dma_write(&mut self, off: usize, data: &[u8]);
    /// DMA 영역 안 `off` 의 장치 주소
    fn dma_addr(&self, off: usize) -> u64;
    fn dma_size(&self) -> usize;
    /// 단조 증가 ms 시계
    fn ms(&mut self) -> u32;
    /// 마이크로초 기다림 (짧은 간격용 — 길어야 1~2 ms)
    fn delay_us(&mut self, us: u32);
    fn fence(&mut self) {}
}

/// 마스크의 가장 낮은 켜진 비트 번호 (`__ffs`)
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
    fn set16(&mut self, a: u32, b: u16) {
        let v = self.r16(a) | b;
        self.w16(a, v);
    }
    fn clr16(&mut self, a: u32, b: u16) {
        let v = self.r16(a) & !b;
        self.w16(a, v);
    }
    fn mask16(&mut self, a: u32, mask: u32, v: u32) {
        let o = u32::from(self.r16(a));
        self.w16(a, ((o & !mask) | (v.wrapping_shl(ffs(mask)) & mask)) as u16);
    }
    fn set32(&mut self, a: u32, b: u32) {
        let v = self.r32(a) | b;
        self.w32(a, v);
    }
    fn clr32(&mut self, a: u32, b: u32) {
        let v = self.r32(a) & !b;
        self.w32(a, v);
    }
    /// `rtw89_write32_mask`: `v` 는 마스크 위치로 밀어서 넣는다
    fn mask32(&mut self, a: u32, mask: u32, v: u32) {
        let o = self.r32(a);
        self.w32(a, (o & !mask) | (v.wrapping_shl(ffs(mask)) & mask));
    }
    /// `rtw89_read32_mask`
    fn get32(&mut self, a: u32, mask: u32) -> u32 {
        (self.r32(a) & mask) >> ffs(mask)
    }
    /// 리눅스 `read_poll_timeout`: `f(읽은 값)` 이 참이 될 때까지 `interval_us` 간격으로 최대 `timeout_us`. 마지막 값을 돌려준다(시간 초과면 `Err`).
    fn poll32(&mut self, a: u32, interval_us: u32, timeout_us: u32, f: impl Fn(u32) -> bool) -> Result<u32, u32> {
        let mut waited = 0u32;
        loop {
            let v = self.r32(a);
            if f(v) {
                return Ok(v);
            }
            if waited >= timeout_us {
                return Err(v);
            }
            self.delay_us(interval_us);
            waited += interval_us;
        }
    }
    fn poll8(&mut self, a: u32, interval_us: u32, timeout_us: u32, f: impl Fn(u8) -> bool) -> Result<u8, u8> {
        let mut waited = 0u32;
        loop {
            let v = self.r8(a);
            if f(v) {
                return Ok(v);
            }
            if waited >= timeout_us {
                return Err(v);
            }
            self.delay_us(interval_us);
            waited += interval_us;
        }
    }
}

impl<T: Bus + ?Sized> RegIo for T {}

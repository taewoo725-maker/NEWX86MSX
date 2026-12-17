// made in Kim.T.W. 수정일 : 2026-11-28
//! 주소: Z80 메모리 주소 [`Addr16`], I/O 포트 [`Port`], 매퍼 뱅크 [`Bank`].
//!
//! 지금 코드에서의 모습(P3-1 조사, 2026-11-28):
//! - 메모리 주소는 `u16` — `z80::Bus::read(addr: u16)`·`write(addr: u16, ..)`, `Devices::mem_read(.., a: u16)`, msx-core 의 `a|addr|adr: u16` 51곳.
//!   8 KiB 칸 번호 `usize::from(a >> 13)`·칸 안 위치 `a & 0x1FFF`(mem.rs·fw.rs), 16 KiB 페이지 `a >> 14`(`>> 13`·`>> 14` 가 msx.rs·cart.rs 에 28곳).
//! - I/O 포트는 버스에서 **16 비트**다: `Devices::io_read(.., port: u16)`·`io_write`·`io_observe`, netcard `io_read(port: u16)` — Z80 이 `OUT (C),r` 때
//!   주소 버스 위 바이트에 B 를 싣기 때문. 장치는 대부분 아래 바이트만 본다(`let p = port as u8;` msx.rs 2곳, `io_owns(dev, port: u8)`, rtc `io_read(port: u8)`).
//!   그래서 [`Port`] 는 u16 을 감싸고 [`Port::low`] 로 아래 바이트를 준다. 칩 크레이트의 `port: u8`(OPL4 `write_fm(port)`·V9990 `read(port)` 등)은
//!   버스 포트가 아니라 칩 안 레지스터 번호(0~15)라 이 타입이 아니다.
//! - 매퍼 뱅크는 `Cart::bank: [u8; 4]`(8 KiB 뱅크), 넓은 뱅크 `Cart::xbank: [u16; 6]`(ASCII16-X·Yamanooto·NEO), `Fw::bank: [u16; 8]`, `dos2_bank: u8`.
//!   [`Bank`] 는 넓은 쪽(u16)을 감싸고, `u8` 칸에 넣을 때만 `TryFrom`.

newtype! {
    /// Z80 메모리 주소 (0000h~FFFFh). 산술은 Z80 처럼 감아 돈다(`wrapping_*` 만 — 주소에 주소를 더할 일은 없음)
    Addr16(u16)
}

impl Addr16 {
    /// `self + d` (감아 돎 — `a.wrapping_add(1)`)
    #[inline]
    pub const fn wrapping_add(self, d: u16) -> Self {
        Self(self.0.wrapping_add(d))
    }
    /// `self - d` (감아 돎)
    #[inline]
    pub const fn wrapping_sub(self, d: u16) -> Self {
        Self(self.0.wrapping_sub(d))
    }
    /// 16 KiB 페이지 번호 0~3 (`a >> 14` — 슬롯 선택 단위)
    #[inline]
    pub fn page(self) -> usize {
        usize::from(self.0 >> 14)
    }
    /// 8 KiB 칸 번호 0~7 (`usize::from(a >> 13)` — 메모리 지도 `MemoryMap` 의 칸)
    #[inline]
    pub fn block8(self) -> usize {
        usize::from(self.0 >> 13)
    }
    /// 8 KiB 칸 안의 위치 0~1FFFh (`usize::from(a & 0x1FFF)`)
    #[inline]
    pub fn offset8(self) -> usize {
        usize::from(self.0 & 0x1FFF)
    }
    /// 아래 바이트
    #[inline]
    pub const fn lo(self) -> u8 {
        self.0.to_le_bytes()[0]
    }
    /// 위 바이트
    #[inline]
    pub const fn hi(self) -> u8 {
        self.0.to_le_bytes()[1]
    }
    /// 아래·위 바이트에서 (Z80 의 작은 끝 단어)
    #[inline]
    pub const fn from_bytes(lo: u8, hi: u8) -> Self {
        Self(u16::from_le_bytes([lo, hi]))
    }
}

/// 첨자로 (넓어지는 변환)
impl From<Addr16> for usize {
    #[inline]
    fn from(a: Addr16) -> usize {
        usize::from(a.0)
    }
}

newtype! {
    /// I/O 포트 — Z80 이 I/O 때 주소 버스에 싣는 16 비트 값 (아래 바이트 = 포트 번호, 위 바이트 = `OUT (C)` 의 B 또는 `OUT (n),A` 의 A)
    Port(u16)
}

impl Port {
    /// 포트 번호 (아래 바이트 — 지금 `port as u8`). 거의 모든 장치는 이것만 본다
    #[inline]
    pub const fn low(self) -> u8 {
        self.0.to_le_bytes()[0]
    }
    /// 위 바이트 (네트워크 카트리지처럼 16 비트로 해독하는 장치)
    #[inline]
    pub const fn high(self) -> u8 {
        self.0.to_le_bytes()[1]
    }
    /// 위·아래 바이트에서
    #[inline]
    pub const fn from_bytes(low: u8, high: u8) -> Self {
        Self(u16::from_le_bytes([low, high]))
    }
}

/// 8 비트 포트 번호에서 (위 바이트 0 — 시험·표에서)
impl From<u8> for Port {
    #[inline]
    fn from(p: u8) -> Self {
        Self(u16::from(p))
    }
}

newtype! {
    /// 매퍼 뱅크 번호 (롬·램 블록 번호, 보통 8 KiB 또는 16 KiB 단위 — 단위는 매퍼가 정함)
    Bank(u16)
}

impl Bank {
    /// 표 첨자로
    #[inline]
    pub fn index(self) -> usize {
        usize::from(self.0)
    }
    /// `self + d` (감아 돎 — 16 KiB 뱅크를 8 KiB 둘로 나눌 때 `v * 2 + 1` 류)
    #[inline]
    pub const fn wrapping_add(self, d: u16) -> Self {
        Self(self.0.wrapping_add(d))
    }
    /// 뱅크 수 `n` 으로 나눈 나머지 (`v % banks8` — 롬보다 큰 뱅크 번호를 감기). `n == 0` 이면 0
    #[inline]
    pub const fn wrap_to(self, n: u16) -> Self {
        match self.0.checked_rem(n) {
            Some(v) => Self(v),
            None => Self(0),
        }
    }
}

/// 레지스터에 쓴 바이트에서 (`Cart::bank[w] = v`)
impl From<u8> for Bank {
    #[inline]
    fn from(v: u8) -> Self {
        Self(u16::from(v))
    }
}

/// 8 비트 뱅크 칸(`Cart::bank: [u8; 4]`)에 넣기 — 256 이상이면 잘리므로 `TryFrom` (지금 `bank as u8`)
impl TryFrom<Bank> for u8 {
    type Error = core::num::TryFromIntError;
    #[inline]
    fn try_from(b: Bank) -> Result<u8, Self::Error> {
        u8::try_from(b.0)
    }
}


// made in Kim.T.W. 수정일 : 2026-11-28
//! 화면: 32 비트 점 [`Rgb32`].
//!
//! 지금 코드에서의 형식(P3-1 조사, 2026-11-28): 에뮬 안의 점은 모두 **`0x00RRGGBB`** 인 `u32` 다 — 작은 끝 메모리 순서로 B, G, R, 0.
//! - V9990 출력 버퍼(`v9990.rs` "점마다 0x00RRGGBB, 작은 끝 4 바이트", `V9990::px`), msx-simd 의 `yuv_to_rgb32`·`rgb32_to_v9_15`,
//!   msx-codec `Player::rgb32`, mmv9 `diffuse8`, 셸 메뉴 색 상수(`overlay.rs` `BACK` 등).
//! - 이 순서는 UEFI GOP 의 `PixelBlueGreenRedReserved8BitPerColor`(hal `uefi_gop.rs` `bgr: pixel_format == 1`)와 같다 — 그래서 셸은 `bgr == true` 이면
//!   그대로 쓰고, GOP 가 RGB 순서(`PixelRedGreenBlueReserved…`, `bgr == false`)이면 R 과 B 를 바꿔 쓴다(`overlay::Canvas::px`, `screen.rs`).
//!   [`Rgb32::to_screen`] 이 그 식이다. 뒤 버퍼(`&mut [u32]`)에 들어간 값은 화면 순서라 [`Rgb32`] 가 아니다.
//! - `Yuv` 점 타입은 두지 않는다: YUV 는 평면 셋(`y`·`u`·`v` 각각 `&[u8]`)으로 다니고(msx-simd 커널 입력), 점 하나로 묶을 곳이 없다.
//! - `&[u32]` ↔ `&[Rgb32]` 조각 바꾸기는 unsafe 가 필요해 여기 두지 않는다(이 크레이트는 `forbid(unsafe_code)`) — P3-2 에서 필요하면 msx-simd 쪽에.

newtype! {
    /// 점 하나 `0x00RRGGBB` (메모리 순서 B, G, R, 0). 맨 위 바이트는 늘 0 으로 쓴다
    Rgb32(u32)
}

impl Rgb32 {
    /// 검정
    pub const BLACK: Self = Self(0);
    /// 흰색
    pub const WHITE: Self = Self(0x00FF_FFFF);

    /// 세 바이트에서 (`r << 16 | g << 8 | b`)
    #[inline]
    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Self {
        Self(u32::from_le_bytes([b, g, r, 0]))
    }
    /// 빨강
    #[inline]
    pub const fn r(self) -> u8 {
        self.0.to_le_bytes()[2]
    }
    /// 초록
    #[inline]
    pub const fn g(self) -> u8 {
        self.0.to_le_bytes()[1]
    }
    /// 파랑
    #[inline]
    pub const fn b(self) -> u8 {
        self.0.to_le_bytes()[0]
    }
    /// `[r, g, b]` (그림 파일·영상 저장의 RGB 줄)
    #[inline]
    pub const fn to_rgb_bytes(self) -> [u8; 3] {
        [self.r(), self.g(), self.b()]
    }
    /// R 과 B 를 바꾼 값 `0x00BBGGRR` (맨 위 바이트는 버림)
    #[inline]
    pub const fn swap_rb(self) -> u32 {
        ((self.0 & 0xFF) << 16) | (self.0 & 0xFF00) | ((self.0 >> 16) & 0xFF)
    }
    /// 화면(GOP 뒤 버퍼)에 쓸 값. `bgr` = GOP 가 B,G,R 순서인가(`Screen::bgr`) — 그렇면 그대로, 아니면 R·B 를 바꿈 (`overlay::Canvas::px` 와 같은 식)
    #[inline]
    pub const fn to_screen(self, bgr: bool) -> u32 {
        if bgr { self.0 } else { self.swap_rb() }
    }
    /// 화면 값에서 거꾸로 (`to_screen` 의 반대 — 스크린샷·영상 녹화가 뒤 버퍼를 읽을 때)
    #[inline]
    pub const fn from_screen(v: u32, bgr: bool) -> Self {
        if bgr { Self(v & 0x00FF_FFFF) } else { Self(Self(v).swap_rb()) }
    }
}


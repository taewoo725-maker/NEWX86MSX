// made in Kim.T.W. 수정일 : 2026-12-19
//! `usb-host` 의 `desc`(제어 요청 8 바이트)·`isoch::Pcm` 에서 이 블록이 쓰는 것만 얼려 옮긴 것.

/// 제어 요청 8바이트.
pub type Setup = [u8; 8];

pub fn setup(req_type: u8, req: u8, value: u16, index: u16, len: u16) -> Setup {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// SET_INTERFACE (대체 설정 고르기)
pub fn set_interface(iface: u8, alt: u8) -> Setup {
    setup(0x01, 11, u16::from(alt), u16::from(iface), 0)
}

/// 장치 쪽 PCM 형식(Type I).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    pub rate: u32,
    pub channels: u8,
    pub subslot: u8,
    pub bits: u8,
}

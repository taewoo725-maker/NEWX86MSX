// made in Kim.T.W. 수정일 : 2026-12-07
//! 서술자 형식·링 배치·수신 판정 — 순수 계산(호스트에서 시험).
//!
//! Realtek C+ 서술자는 16 바이트: `opts1`(소유·마지막·처음·길이) · `opts2`(VLAN 등, 우리는 0) · 버퍼 주소 하위 32비트 · 상위 32비트.
//! 소유 비트(OWN)가 1 이면 칩 것, 0 이면 드라이버 것. 링의 마지막 서술자에는 EOR 를 달아 칩이 처음으로 돌아가게 한다.
//! 서술자 배열은 256 바이트 정렬이어야 한다.

/// 서술자 크기(바이트)
pub const DESC_SIZE: usize = 16;
/// 서술자 필드 위치(바이트)
pub const OFF_OPTS1: usize = 0;
pub const OFF_OPTS2: usize = 4;
pub const OFF_ADDR_LO: usize = 8;
pub const OFF_ADDR_HI: usize = 12;

/// 소유(1 = 칩)
pub const OWN: u32 = 1 << 31;
/// 링 끝
pub const EOR: u32 = 1 << 30;
/// 첫 조각
pub const FS: u32 = 1 << 29;
/// 마지막 조각
pub const LS: u32 = 1 << 28;

/// 수신 길이 칸: 8168 계열은 13비트, 8125 는 14비트(둘 다 FCS 4바이트 포함)
pub const RX_LEN_MASK_8168: u32 = 0x1FFF;
pub const RX_LEN_MASK_8125: u32 = 0x3FFF;
/// 수신 오류 요약 비트: 8168 계열 21, 8125 20
pub const RX_ERR_8168: u32 = 1 << 21;
pub const RX_ERR_8125: u32 = 1 << 20;

/// 링 크기
pub const TX_N: usize = 32;
pub const RX_N: usize = 128;
/// 프레임 버퍼 하나의 크기(서술자 길이 칸에 이 값을 쓴다)
pub const BUF: usize = 2048;
/// 보낼 수 있는 최대 프레임(이더넷 머리 포함, FCS 제외): 버퍼 안에 들어가는 것
pub const MAX_TX: usize = 1600;
/// 이더넷 최소 프레임(FCS 제외) — 짧으면 0 으로 채워 보낸다(칩이 안 채우는 판이 있음)
pub const MIN_FRAME: usize = 60;
/// 칩에 알려 주는 최대 수신 크기(바이트): 버퍼보다 작게 해서 한 프레임이 항상 버퍼 하나에 들어가게
pub const RX_MAX: u16 = 0x07F0;

/// DMA 메모리 안 배치(오프셋). 서술자 두 배열은 첫 쪽(4 KiB) 안에 256 바이트 정렬로, 버퍼는 둘째 쪽부터.
pub const TX_RING_OFF: usize = 0;
pub const RX_RING_OFF: usize = 512;
pub const RX_BUF_OFF: usize = 4096;
pub const TX_BUF_OFF: usize = RX_BUF_OFF + RX_N * BUF;
/// 필요한 메모리(바이트)와 쪽 수
pub const MEM_BYTES: usize = TX_BUF_OFF + TX_N * BUF;
pub const MEM_PAGES: usize = MEM_BYTES / 4096;

const _: () = assert!(TX_N * DESC_SIZE <= RX_RING_OFF - TX_RING_OFF);
const _: () = assert!(RX_RING_OFF + RX_N * DESC_SIZE <= RX_BUF_OFF);
const _: () = assert!(TX_RING_OFF.is_multiple_of(256) && RX_RING_OFF.is_multiple_of(256));
const _: () = assert!(MEM_BYTES.is_multiple_of(4096) && BUF <= 0x3FFF);

pub const fn tx_desc(i: usize) -> usize {
    TX_RING_OFF + i * DESC_SIZE
}
pub const fn rx_desc(i: usize) -> usize {
    RX_RING_OFF + i * DESC_SIZE
}
pub const fn tx_buf(i: usize) -> usize {
    TX_BUF_OFF + i * BUF
}
pub const fn rx_buf(i: usize) -> usize {
    RX_BUF_OFF + i * BUF
}

/// 링에서 다음 칸
pub const fn next(i: usize, n: usize) -> usize {
    if i + 1 == n { 0 } else { i + 1 }
}

/// 보낼 서술자의 `opts1`: 소유 + 첫·마지막 조각 + 길이, 링 마지막이면 EOR
pub const fn tx_opts1(len: usize, last_in_ring: bool) -> u32 {
    OWN | FS | LS | (len as u32 & 0x3FFF) | if last_in_ring { EOR } else { 0 }
}

/// 받기 서술자(칩에 돌려줄 때)의 `opts1`: 소유 + 버퍼 크기, 링 마지막이면 EOR
pub const fn rx_opts1(last_in_ring: bool) -> u32 {
    OWN | BUF as u32 | if last_in_ring { EOR } else { 0 }
}

/// 보낼 때 실제 길이(짧은 프레임은 [`MIN_FRAME`] 으로 채움). 너무 크면 `None`.
pub fn tx_len(frame_len: usize) -> Option<usize> {
    if frame_len == 0 || frame_len > MAX_TX {
        return None;
    }
    Some(frame_len.max(MIN_FRAME))
}

/// 받은 서술자 판정
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RxVerdict {
    /// 아직 칩 것(받은 것 없음)
    Pending,
    /// 정상 프레임: FCS 를 뺀 길이
    Frame(usize),
    /// 오류 프레임(CRC·짧음·긺·조각남): 버리고 서술자를 돌려준다
    Bad,
}

/// 받은 서술자의 `opts1` 을 판정한다(`mask`·`err` = 계열별 길이 마스크·오류 비트).
/// 한 프레임이 버퍼 하나를 넘어(첫·마지막 조각이 둘 다 서지 않음) 조각나면 버린다. FCS 4바이트는 길이에서 뺀다.
pub fn classify_rx(opts1: u32, mask: u32, err: u32) -> RxVerdict {
    if opts1 & OWN != 0 {
        return RxVerdict::Pending;
    }
    if opts1 & (FS | LS) != (FS | LS) || opts1 & err != 0 {
        return RxVerdict::Bad;
    }
    let total = (opts1 & mask) as usize;
    if !(14 + 4..=BUF).contains(&total) {
        return RxVerdict::Bad;
    }
    RxVerdict::Frame(total - 4)
}

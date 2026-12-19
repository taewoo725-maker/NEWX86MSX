// made in Kim.T.W. 수정일 : 2026-12-19
//! 초기화 실패 이유·복구 이유·실패 때 돌려주는 꾸러미 — nic-pci `rtl.rs` 의 정의 부분만 옮김 (e1000 드라이버가 같은 이름으로 쓴다).

/// 복구 이유 — 통계에 숫자로 남는다
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Why {
    None = 0,
    /// 인터럽트 상태의 시스템 오류 비트
    SysErr = 1,
    /// 송신 서술자가 오래 칩에 묶여 있음
    TxStall = 2,
    /// 레지스터가 전부 1(칩이 사라짐/링크 아래로 내려감)
    Gone = 3,
}

/// 초기화 실패 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitError {
    /// 계열을 구동하지 않음(RTL8126·8127 등)
    Unsupported,
    /// 레지스터가 전부 1 — 장치가 응답하지 않음
    NoResponse,
    /// 소프트 리셋이 끝나지 않음
    ResetTimeout,
    /// 8125 의 알 수 없는 판(TxConfig 값을 담는다)
    UnknownChip8125(u32),
    /// MAC 주소가 쓸 수 없는 값(전부 0·전부 1·멀티캐스트)
    BadMac,
    /// DMA 메모리가 모자람
    MemTooSmall,
    /// 서술자 주소가 4 GiB 아래·256 정렬이 아님
    BadMem,
    /// PHY 레지스터 읽기·쓰기가 끝나지 않음
    PhyTimeout,
    /// virtio: 모던(1.x) 기능 목록이 없거나 영역이 모자람(레거시 I/O 전용 장치)
    NoCaps,
    /// virtio: VERSION_1 이 없거나 장치가 우리가 고른 기능을 거절함(FEATURES_OK 가 안 남)
    Features,
    /// virtio: 가상큐를 쓸 수 없음(크기 0·켜지지 않음)
    Queue,
}

/// 초기화 실패 때 칩·메모리를 돌려준다(부른 쪽이 메모리를 펌웨어에 돌려줘야 하므로)
pub struct Failed<H, M> {
    pub err: InitError,
    pub hw: H,
    pub mem: M,
}

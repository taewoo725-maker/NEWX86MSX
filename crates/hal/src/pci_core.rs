// made in Kim.T.W. 수정일 : 2026-11-28
//! PCI 설정 공간 순수 해석 — BAR 값·기능 목록 따라가기. 펌웨어를 부르지 않으므로 호스트에서 시험된다(쓰는 쪽은 `uefi::bus::PciDev`).

/// BAR 하나의 해석 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    /// 물리 주소(메모리 BAR) 또는 I/O 포트 번호(I/O BAR)
    pub addr: u64,
    /// I/O 공간 BAR 인가
    pub io: bool,
    /// 64비트 메모리 BAR 인가
    pub is64: bool,
}

/// BAR 레지스터 값(`lo`, 64비트면 다음 BAR 의 `hi`)을 해석한다. 주소가 0 이면(할당 안 됨) `None`.
pub fn decode_bar(lo: u32, hi: u32) -> Option<Bar> {
    if lo & 1 != 0 {
        let a = u64::from(lo & !3);
        return (a != 0).then_some(Bar { addr: a, io: true, is64: false });
    }
    let is64 = (lo >> 1) & 3 == 2;
    let a = u64::from(lo & !0xf) | if is64 { u64::from(hi) << 32 } else { 0 };
    (a != 0).then_some(Bar { addr: a, io: false, is64 })
}

/// 기능 목록을 따라가 `id` 인 항목의 위치를 찾는다. `read(오프셋)` 은 설정 공간의 32비트를 읽는 함수.
/// 목록 시작 = 0x34 의 아래 바이트(상태 레지스터의 "기능 목록 있음" 비트 4 가 있어야 함). 고리·잘못된 값은 48 걸음에서 멈춘다.
pub fn walk_caps(mut read: impl FnMut(u32) -> Option<u32>, id: u8) -> Option<u32> {
    let status = read(0x04)? >> 16;
    if status & 0x10 == 0 {
        return None;
    }
    let mut p = read(0x34)? & 0xFC;
    for _ in 0..48 {
        if p < 0x40 {
            return None;
        }
        let v = read(p)?;
        if (v & 0xFF) as u8 == id {
            return Some(p);
        }
        p = (v >> 8) & 0xFC;
    }
    None
}


// made in Kim.T.W. 수정일 : 2026-11-24
//! 저장장치에 보내는 SCSI 명령(CDB)과 응답 해석 — USB 메모리가 쓰는 범위만 (SBC/SPC).
//! 숫자는 모두 큰 쪽 먼저(big-endian).

/// TEST UNIT READY — 매체가 준비됐는지.
pub fn test_unit_ready() -> [u8; 6] {
    [0x00, 0, 0, 0, 0, 0]
}

/// REQUEST SENSE — 직전 실패 이유를 `alloc`바이트로 받음(보통 18).
pub fn request_sense(alloc: u8) -> [u8; 6] {
    [0x03, 0, 0, 0, alloc, 0]
}

/// INQUIRY — 장치 종류·이름을 `alloc`바이트로 받음(보통 36).
pub fn inquiry(alloc: u8) -> [u8; 6] {
    [0x12, 0, 0, 0, alloc, 0]
}

/// READ CAPACITY(10) — 마지막 블록 번호와 블록 크기(응답 8바이트).
pub fn read_capacity10() -> [u8; 10] {
    [0x25, 0, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// READ(10) — `lba`부터 `blocks`개 블록.
pub fn read10(lba: u32, blocks: u16) -> [u8; 10] {
    let l = lba.to_be_bytes();
    let n = blocks.to_be_bytes();
    [0x28, 0, l[0], l[1], l[2], l[3], 0, n[0], n[1], 0]
}

/// WRITE(10) — `lba`부터 `blocks`개 블록. (쓰기는 설계안 §5 관문을 통과한 뒤에만 쓴다.)
pub fn write10(lba: u32, blocks: u16) -> [u8; 10] {
    let mut c = read10(lba, blocks);
    c[0] = 0x2A;
    c
}

/// SYNCHRONIZE CACHE(10) — 장치 캐시의 쓰기를 매체에 확정(쓰기 안전).
pub fn synchronize_cache10() -> [u8; 10] {
    [0x35, 0, 0, 0, 0, 0, 0, 0, 0, 0]
}

/// READ CAPACITY(10) 응답 → (블록 수, 블록 크기). 마지막 블록 번호가 0xFFFFFFFF 이면 2 TiB 넘음 → READ CAPACITY(16) 필요(`None`).
pub fn parse_capacity10(b: &[u8; 8]) -> Option<(u64, u32)> {
    let last = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
    let bs = u32::from_be_bytes([b[4], b[5], b[6], b[7]]);
    if last == u32::MAX || bs == 0 {
        return None;
    }
    Some((u64::from(last) + 1, bs))
}

/// REQUEST SENSE 응답(고정 형식)의 (감지 키, ASC, ASCQ). 예: (2, 0x3A, 0) = 매체 없음, (6, 0x28, 0) = 매체 바뀜.
pub fn parse_sense(b: &[u8]) -> Option<(u8, u8, u8)> {
    if b.len() < 14 || (b[0] & 0x7f) != 0x70 && (b[0] & 0x7f) != 0x71 {
        return None;
    }
    Some((b[2] & 0x0f, b[12], b[13]))
}

/// INQUIRY 응답의 (장치 종류, 떼어낼 수 있는지). 장치 종류 0 = 블록 장치(디스크·USB 메모리).
pub fn parse_inquiry(b: &[u8]) -> Option<(u8, bool)> {
    if b.len() < 2 {
        return None;
    }
    Some((b[0] & 0x1f, b[1] & 0x80 != 0))
}


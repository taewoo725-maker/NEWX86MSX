// made in Kim.T.W. 수정일 : 2026-11-24
//! USB 대용량 저장 Bulk-Only Transport (USB Mass Storage Class BOT 1.0).
//!
//! 한 번의 읽기·쓰기 = ① 명령 꾸러미(CBW 31바이트)를 bulk OUT 으로 → ② 데이터(있으면) → ③ 상태(CSW 13바이트)를 bulk IN 으로.
//! 상태의 꼬리표(tag)가 명령과 같아야 하고, 상태 값이 0(성공)이어야 "끝났다"로 본다(쓰기 안전 — 설계안 §5).

/// 명령 꾸러미 서명 "USBC".
pub const CBW_SIGNATURE: u32 = 0x4342_5355;
/// 상태 서명 "USBS".
pub const CSW_SIGNATURE: u32 = 0x5342_5355;

/// CBW(31바이트)를 만든다. `cdb`는 1..=16 바이트 SCSI 명령.
pub fn cbw(tag: u32, data_len: u32, dir_in: bool, lun: u8, cdb: &[u8]) -> [u8; 31] {
    debug_assert!((1..=16).contains(&cdb.len()));
    let mut b = [0u8; 31];
    b[0..4].copy_from_slice(&CBW_SIGNATURE.to_le_bytes());
    b[4..8].copy_from_slice(&tag.to_le_bytes());
    b[8..12].copy_from_slice(&data_len.to_le_bytes());
    b[12] = if dir_in { 0x80 } else { 0x00 };
    b[13] = lun & 0x0f;
    let n = cdb.len().min(16);
    b[14] = n as u8;
    b[15..15 + n].copy_from_slice(&cdb[..n]);
    b
}

/// 상태(CSW) 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CswStatus {
    /// 성공 (`residue` = 장치가 덜 보낸/덜 받은 바이트)
    Passed { residue: u32 },
    /// 명령 실패 — REQUEST SENSE 로 이유를 물어야 함
    Failed { residue: u32 },
    /// 단계 오류 — 장치를 리셋해야 함(Bulk-Only Mass Storage Reset)
    PhaseError,
}

/// 상태를 해석할 때의 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CswError {
    /// 13바이트가 아님
    BadLength,
    /// 서명이 "USBS"가 아님
    BadSignature,
    /// 꼬리표가 보낸 명령과 다름(다른 명령의 상태이거나 깨진 데이터)
    TagMismatch,
    /// 알 수 없는 상태 값
    BadStatus(u8),
}

/// CSW(13바이트)를 해석한다. 보낸 명령의 꼬리표 `tag`와 같아야 한다.
pub fn parse_csw(b: &[u8], tag: u32) -> Result<CswStatus, CswError> {
    if b.len() != 13 {
        return Err(CswError::BadLength);
    }
    let le = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    if le(0) != CSW_SIGNATURE {
        return Err(CswError::BadSignature);
    }
    if le(4) != tag {
        return Err(CswError::TagMismatch);
    }
    let residue = le(8);
    match b[12] {
        0 => Ok(CswStatus::Passed { residue }),
        1 => Ok(CswStatus::Failed { residue }),
        2 => Ok(CswStatus::PhaseError),
        s => Err(CswError::BadStatus(s)),
    }
}

/// 꼬리표 생성기 — 명령마다 다른 값(0은 피함).
#[derive(Debug, Default)]
pub struct Tags(u32);

impl Tags {
    pub fn next_tag(&mut self) -> u32 {
        self.0 = self.0.wrapping_add(1);
        if self.0 == 0 {
            self.0 = 1;
        }
        self.0
    }
}


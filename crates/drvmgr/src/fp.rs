// made in Kim.T.W. 수정일 : 2026-12-19
//! PC 지문 — "이 PC" 를 가리키는 8 바이트.
//!
//! 재료: SMBIOS 시스템 정보(형식 1)의 UUID(메인보드마다 다름) + 무선 칩의 PCI 번호(vid·did·부속 vid·did).
//! UUID 가 없거나 비어 있으면(모두 0·모두 FF) PCI 번호만 쓴다 — 같은 모델의 노트북은 같은 지문이 되지만 같은 하드웨어라 결과도 같다고 본다.
//! 지문 = SHA-256("X86MSX-PC" ‖ UUID 16 ‖ vid ‖ did ‖ svid ‖ sdid) 의 앞 8 바이트.

use crate::sha256;

/// SMBIOS 구조 표(형식 1 을 찾을 바이트들)에서 시스템 UUID. 비어 있으면 `None`.
pub fn smbios_uuid(table: &[u8]) -> Option<[u8; 16]> {
    let mut o = 0usize;
    // 구조: 형식 1, 길이 1, 손잡이 2, … 형식 칸(길이만큼) 뒤에 글 묶음(0 두 개로 끝)
    while o + 4 <= table.len() {
        let (ty, len) = (table[o], usize::from(table[o + 1]));
        if len < 4 || o + len > table.len() {
            return None;
        }
        if ty == 1 && len >= 0x19 {
            let u: [u8; 16] = table[o + 8..o + 24].try_into().ok()?;
            if u.iter().all(|&b| b == 0) || u.iter().all(|&b| b == 0xFF) {
                return None;
            }
            return Some(u);
        }
        if ty == 127 {
            return None; // 끝 표시
        }
        // 글 묶음 건너뛰기
        let mut s = o + len;
        loop {
            if s + 1 >= table.len() {
                return None;
            }
            if table[s] == 0 && table[s + 1] == 0 {
                s += 2;
                break;
            }
            s += 1;
        }
        o = s;
    }
    None
}

/// PC 지문 (위 설명)
pub fn pc_fingerprint(uuid: Option<[u8; 16]>, vid: u16, did: u16, svid: u16, sdid: u16) -> [u8; 8] {
    let mut m = [0u8; 9 + 16 + 8];
    m[..9].copy_from_slice(b"X86MSX-PC");
    if let Some(u) = uuid {
        m[9..25].copy_from_slice(&u);
    }
    m[25..27].copy_from_slice(&vid.to_le_bytes());
    m[27..29].copy_from_slice(&did.to_le_bytes());
    m[29..31].copy_from_slice(&svid.to_le_bytes());
    m[31..33].copy_from_slice(&sdid.to_le_bytes());
    let h = sha256::sha256(&m);
    let mut o = [0u8; 8];
    o.copy_from_slice(&h[..8]);
    o
}

/// 기록용 16 자 글
pub struct Hex8(pub [u8; 8]);

impl core::fmt::Display for Hex8 {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}


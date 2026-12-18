// made in Kim.T.W. 수정일 : 2026-12-19
//! "시도 중" 표시와 "이 PC 에서 안 되는 파일" 목록 — UEFI 변수에 두는 16 바이트 칸들 (종류와 상관없는 공통 부분).
//!
//! - `X86MsxDrvTry` (칸 하나): 블록 드라이버의 `start` 를 부르기 **바로 앞**(부팅, 메인 코어)에 쓰고 돌아오면 지운다.
//!   다음 부팅에 이것이 남아 있으면 그 파일을 켜다가 멈췄거나 다시 시작된 것 → 그 파일을 "안 되는 파일" 에 넣고 지운다.
//! - `X86MsxDrvBad` (칸 최대 [`MAX_BAD`] 개): 이 PC 에서 켜다 멈춤·켜기 실패한 파일. UEFI 변수는 그 PC 의 NVRAM 이라 저절로 PC 마다다.
//!
//! 쓰기는 모두 부팅 중(MSX 가 돌기 전)에만 한다 — MSX 가 도는 동안은 쓰지 않는다(플래시 쓰기는 수십 ms 걸릴 수 있음).
//! 한 칸 = 종류 u32 + vid u16 + did u16 + 파일 지문 앞 8 바이트.

pub const TRY_VAR: &str = "X86MsxDrvTry";
pub const BAD_VAR: &str = "X86MsxDrvBad";
pub const ENTRY: usize = 16;
pub const MAX_BAD: usize = 8;

/// 한 칸
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mark {
    pub class: u32,
    pub chip: (u16, u16),
    pub sha8: [u8; 8],
}

impl Mark {
    pub fn new(class: u32, chip: (u16, u16), sha: &[u8; 32]) -> Self {
        let mut s = [0u8; 8];
        s.copy_from_slice(&sha[..8]);
        Self { class, chip, sha8: s }
    }

    pub fn bytes(&self) -> [u8; ENTRY] {
        let mut o = [0u8; ENTRY];
        o[..4].copy_from_slice(&self.class.to_le_bytes());
        o[4..6].copy_from_slice(&self.chip.0.to_le_bytes());
        o[6..8].copy_from_slice(&self.chip.1.to_le_bytes());
        o[8..].copy_from_slice(&self.sha8);
        o
    }

    pub fn from(b: &[u8]) -> Option<Self> {
        let b: &[u8; ENTRY] = b.get(..ENTRY)?.try_into().ok()?;
        let mut s = [0u8; 8];
        s.copy_from_slice(&b[8..]);
        Some(Self { class: u32::from_le_bytes([b[0], b[1], b[2], b[3]]), chip: (u16::from_le_bytes([b[4], b[5]]), u16::from_le_bytes([b[6], b[7]])), sha8: s })
    }

    /// 이 파일 지문인가
    pub fn is(&self, class: u32, chip: (u16, u16), sha: &[u8; 32]) -> bool {
        self.class == class && self.chip == chip && self.sha8 == sha[..8]
    }
}

/// 목록 바이트(칸 × n)에 이 파일이 있나
pub fn bad_has(list: &[u8], class: u32, chip: (u16, u16), sha: &[u8; 32]) -> bool {
    list.as_chunks::<ENTRY>().0.iter().filter_map(|c| Mark::from(c)).any(|m| m.is(class, chip, sha))
}

/// 목록에 더한 새 바이트를 `out` 에 (길이). 같은 칸은 한 번만, 넘치면 오래된 것부터 버린다.
pub fn bad_add(list: &[u8], m: &Mark, out: &mut [u8; ENTRY * MAX_BAD]) -> usize {
    let mut n = 0;
    let old: [Option<Mark>; MAX_BAD] = core::array::from_fn(|i| list.get(i * ENTRY..(i + 1) * ENTRY).and_then(Mark::from));
    let keep = old.iter().flatten().filter(|o| *o != m).count();
    let skip = (keep + 1).saturating_sub(MAX_BAD);
    for o in old.iter().flatten().filter(|o| *o != m).skip(skip) {
        out[n..n + ENTRY].copy_from_slice(&o.bytes());
        n += ENTRY;
    }
    out[n..n + ENTRY].copy_from_slice(&m.bytes());
    n + ENTRY
}


// made in Kim.T.W. 수정일 : 2026-12-23
//! 블록 장치 위의 **읽기 전용** 파일 시스템 (IO1-5, `docs\USB사용조사_v9.0.23.md`).
//!
//! 컨트롤러를 우리가 넘겨받으면 펌웨어 파일 시스템(`EFI_FILE_PROTOCOL`)이 사라지므로, ini·ROM·로그를 읽을 길이 필요하다.
//! 9.0.23 C 코드(`kernel/fat.c`·`exfat.c`)와 같은 모양으로 **섹터 읽기 함수만** 받아 동작한다 → 호스트에서 이미지 파일로 시험.
//!
//! - [`BlockRead`]: 섹터 읽기 특성(512바이트 섹터)
//! - `part`: MBR·GPT 파티션 찾기
//! - `fat`: FAT12/16/32 + 긴 이름(VFAT)
//! - `exfat`: exFAT
//!
//! 할당 없음(`alloc` 미사용), `unsafe` 없음. 경로는 `\` 또는 `/`로 나누고 대소문자를 가리지 않는다.
#![no_std]
#![forbid(unsafe_code)]

pub mod exfat;
mod exfat_create;
pub mod fat;
pub mod fat_create;
pub mod grow;
mod fat_write;
pub use fat_write::SaveJob;
pub mod part;
pub mod volume;

/// 폴더를 훑을 때 한 번에 읽는 섹터 수 (한 섹터씩 읽으면 큰 폴더에서 USB 명령이 수천 번이 됨)
pub(crate) const DIR_RUN: u32 = 8;

/// 섹터 읽기. 섹터는 512바이트로 가정한다(USB 메모리는 거의 512; 4Kn 장치는 어댑터가 512 단위로 보여 줄 것).
pub trait BlockRead {
    /// `lba`부터 `buf.len() / 512`개 섹터를 `buf`에 읽는다. `buf.len()`은 512의 배수.
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError>;
}

/// 섹터 쓰기(쓰기 단계 IO1-6). 쓴 것이 장치 캐시에만 있을 수 있으므로 순서가 중요한 곳에서는 [`flush`](BlockWrite::flush)를 부른다.
pub trait BlockWrite: BlockRead {
    /// `lba`부터 `buf.len() / 512`개 섹터를 쓴다. `buf.len()`은 512의 배수.
    fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), IoError>;
    /// 지금까지 쓴 것이 매체에 확정될 때까지 기다린다(SCSI SYNCHRONIZE CACHE). 이 앞의 쓰기는 이 뒤의 쓰기보다 먼저 확정된다.
    fn flush(&mut self) -> Result<(), IoError>;
}

/// 장치 읽기 실패.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IoError;

/// 파일 시스템 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// 장치 읽기 실패
    Io,
    /// 이 파일 시스템이 아니거나 구조가 깨짐(무엇이 이상한지)
    Corrupt(&'static str),
    /// 지원하지 않는 변형(무엇)
    Unsupported(&'static str),
    /// 경로에 해당하는 파일·폴더가 없음
    NotFound,
    /// 폴더 자리에 파일(또는 반대)
    WrongKind,
    /// 클러스터 사슬이 너무 길거나 돌고 있음
    BadChain,
    /// 빈 클러스터가 모자람
    NoSpace,
    /// 쓰기 범위가 파일 크기를 넘음(제자리 쓰기는 크기를 못 바꿈)
    OutOfRange,
    /// 같은 이름이 이미 있음
    Exists,
    /// 쓸 수 없는 이름(빈 이름·금지 문자·너무 김·끝이 점/공백)
    InvalidName,
    /// 폴더에 빈 칸이 없음(고정 크기 루트 폴더가 가득 참)
    DirFull,
    /// 폴더가 비어 있지 않아 못 지움
    NotEmpty,
}

impl From<IoError> for Error {
    fn from(_: IoError) -> Self {
        Error::Io
    }
}

/// 파일 또는 폴더 하나(찾은 결과).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub is_dir: bool,
    pub size: u64,
    /// 첫 클러스터(FAT12/16 의 루트 폴더 = 0)
    pub cluster: u32,
    /// exFAT: 클러스터가 이어져 있어 FAT 를 안 본다(NoFatChain)
    pub contiguous: bool,
    /// 디렉터리 항목(FAT: 짧은 이름 항목)의 위치 (장치 LBA, 섹터 안 바이트 위치). 루트 폴더는 `None`. 크기·첫 클러스터를 고칠 때 쓴다.
    pub entry: Option<(u64, u16)>,
}

/// 이름(UTF-8, 최대 255자 × 최대 3바이트).
#[derive(Clone, Copy)]
pub struct Name {
    buf: [u8; 768],
    len: usize,
}

impl Name {
    pub const fn new() -> Self {
        Self { buf: [0; 768], len: 0 }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("?")
    }

    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// 글자 하나를 덧붙인다(가득 차면 무시).
    pub(crate) fn push(&mut self, c: char) {
        let mut tmp = [0u8; 4];
        let s = c.encode_utf8(&mut tmp);
        if self.len + s.len() <= self.buf.len() {
            self.buf[self.len..self.len + s.len()].copy_from_slice(s.as_bytes());
            self.len += s.len();
        }
    }

}

impl Default for Name {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// 폴더 목록의 항목 하나.
#[derive(Debug, Clone, Copy)]
pub struct DirEntry {
    pub name: Name,
    pub node: Node,
    /// 고친 날짜·시각 (FAT 꼴 `날짜 << 16 | 시각`, 없으면 0)
    pub mtime: u32,
}

/// 이름 두 개가 같은지(대소문자 무시, 유니코드 단순 접기).
pub(crate) fn names_equal(a: &str, b: &str) -> bool {
    let mut x = a.chars().flat_map(char::to_lowercase);
    let mut y = b.chars().flat_map(char::to_lowercase);
    loop {
        match (x.next(), y.next()) {
            (None, None) => return true,
            (Some(p), Some(q)) if p == q => {}
            _ => return false,
        }
    }
}

/// 경로를 `\` 또는 `/` 로 나눈 조각들(빈 조각 제외).
pub(crate) fn components(path: &str) -> impl Iterator<Item = &str> {
    path.split(['\\', '/']).filter(|s| !s.is_empty())
}

/// 파일 안 "n 번째 클러스터가 어디인가"를 기억하는 작은 캐시(4칸). 큰 파일(하드 이미지)을 앞에서부터 이어 읽거나 같은 곳을 되풀이해 읽을 때
/// FAT 사슬을 처음부터 다시 따라가지 않게 한다. 사슬이 바뀌는 쓰기(만들기·지우기·바꾸기)에서는 비운다.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ChainCache {
    /// (파일의 첫 클러스터(0 = 빈 칸), 클러스터 순번, 그 클러스터 번호)
    e: [(u32, u32, u32); 4],
    next: usize,
}

/// 이만큼(클러스터) 안쪽으로 나아간 자리는 같은 줄의 이어 읽기로 본다
const SAME_LINE: u32 = 64;

/// 이보다 멀리(클러스터) 따라갈 때만 FAT 를 큰 묶음으로 읽는다 (가까우면 섹터 하나로 됨)
pub(crate) const FAR: u32 = 128;

/// 큰 묶음으로 사슬을 따라갈 때 처음 읽는 섹터 수 (이어지면 두 배씩 늘림)
const FAT_RUN: usize = 8;

/// FAT 의 자리와 모양 ([`follow`])
pub(crate) struct FatShape {
    pub lba: u64,
    /// 항목 하나의 바이트 수 (2 = FAT16, 4 = FAT32·exFAT)
    pub width: usize,
    pub clusters: u32,
    /// 항목에서 클러스터 번호로 쓰는 비트
    pub mask: u32,
}

/// 클러스터 `c` 에서 사슬을 `steps` 번 따라간 클러스터. FAT 를 `buf` 에 묶음으로 읽는다.
/// 섹터 하나씩 읽으면 8 KB 클러스터의 1 GB 파일 끝을 찾는 데 USB 명령이 천 번(0.5 초)이라, 그동안 다른 읽기가 모두 밀렸다 (2026-12-23 실기)
pub(crate) fn follow<R: BlockRead>(r: &mut R, fat: &FatShape, mut c: u32, steps: u32, buf: &mut [u8]) -> Result<u32, Error> {
    let total = ((fat.clusters as usize + 2) * fat.width).div_ceil(512);
    let max = buf.len() / 512;
    if max == 0 {
        return Err(Error::Io);
    }
    let (mut at, mut have, mut run) = (0usize, 0usize, 0usize); // 읽어 둔 묶음의 시작·섹터 수, 다음에 읽을 크기의 바탕
    for _ in 0..steps {
        let off = c as usize * fat.width;
        let s = off / 512;
        if have == 0 || s < at || s >= at + have {
            if s >= total {
                return Err(Error::BadChain);
            }
            run = if have != 0 && s == at + have { run * 2 } else { FAT_RUN }.min(max);
            (at, have) = (s, run.min(total - s));
            r.read(fat.lba + s as u64, &mut buf[..have * 512])?;
        }
        let o = off - at * 512;
        let v = match fat.width {
            2 => u32::from(u16::from_le_bytes([buf[o], buf[o + 1]])),
            _ => u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]),
        } & fat.mask;
        // 사슬 끝·불량 표시도 클러스터 수보다 큰 값
        if v < 2 || v >= fat.clusters + 2 {
            return Err(Error::BadChain);
        }
        c = v;
    }
    Ok(c)
}

impl ChainCache {
    pub(crate) const fn new() -> Self {
        Self { e: [(0, 0, 0); 4], next: 0 }
    }

    /// 순번 `idx` 이하에서 가장 가까운 기억된 자리 `(순번, 클러스터)`. 없으면 처음 `(0, first)`.
    pub(crate) fn find(&self, first: u32, idx: u32) -> (u32, u32) {
        let mut best = (0, first);
        for &(f, i, c) in &self.e {
            if f == first && f != 0 && i <= idx && i >= best.0 {
                best = (i, c);
            }
        }
        best
    }

    pub(crate) fn put(&mut self, first: u32, idx: u32, c: u32) {
        if first == 0 {
            return;
        }
        // 앞으로 이어 읽는 줄은 제 칸을 고쳐 씀 (한 줄이 네 칸을 다 차지해, 멀리 있는 다른 자리를 잊고 사슬을 처음부터 다시 따라가지 않게)
        let slot = match self.e.iter().position(|&(f, i, _)| f == first && i <= idx && idx - i <= SAME_LINE) {
            Some(k) => k,
            None => {
                let k = self.next;
                self.next = (self.next + 1) % self.e.len();
                k
            }
        };
        self.e[slot] = (first, idx, c);
    }

    pub(crate) fn clear(&mut self) {
        self.e = [(0, 0, 0); 4];
    }
}

/// 읽기 위치 → 연속 구간 하나 `(장치 LBA, 섹터 수)`로 표시할 때 쓰는 콜백 형식(가상 하드 이미지를 섹터 단위로 읽기 위한 것).
pub type ExtentFn<'a> = &'a mut dyn FnMut(u64, u64);


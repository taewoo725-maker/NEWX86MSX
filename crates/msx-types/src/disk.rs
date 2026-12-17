// made in Kim.T.W. 수정일 : 2026-11-28
//! 디스크: 섹터 번호 [`Lba`], FAT 클러스터 번호 [`ClusterNo`]. (P3-1 은 정의만 — 쓰는 쪽은 msx-core 의 디스크·가상 하드와 `fs`·`io-usb`, P3-2·P5)
//!
//! 지금 코드에서의 모습(P3-1 조사, 2026-11-28): `lba: u32` 41곳(msx-core 의 MSX 쪽 디스크·IDE·SCSI — 28 비트·32 비트 LBA),
//! `lba: u64` 42곳(`fs`·`io-usb`·`usb-host`·`hal` 의 USB MSC·펌웨어 BlockIo). 클러스터는 `clus: u16` 6곳(FAT12/16), `clus|cl|cluster: u32` 5곳(FAT32·VFAT).
//! 그래서 [`Lba`] 는 넓은 u64, [`ClusterNo`] 는 u32 를 감싸고, 좁은 쪽으로 갈 때만 `TryFrom`.

newtype! {
    /// 논리 블록(섹터) 번호. 섹터 크기는 장치가 정함(보통 512)
    Lba(u64)
}

impl Lba {
    /// `self + n` 섹터, 넘치면 `None` (여러 섹터 읽기의 끝 계산)
    #[inline]
    pub const fn checked_add(self, n: u64) -> Option<Self> {
        match self.0.checked_add(n) {
            Some(v) => Some(Self(v)),
            None => None,
        }
    }
    /// 바이트 위치 `self * sector_size`, 넘치면 `None` (이미지 파일 안 위치)
    #[inline]
    pub const fn byte_offset(self, sector_size: u64) -> Option<u64> {
        self.0.checked_mul(sector_size)
    }
}

/// MSX 쪽 32 비트 LBA 에서 (넓어지는 변환)
impl From<u32> for Lba {
    #[inline]
    fn from(v: u32) -> Self {
        Self(u64::from(v))
    }
}

/// 32 비트 LBA 칸(IDE·SCSI·MSX 디스크)으로 — 2^32 이상이면 잘리므로 `TryFrom`
impl TryFrom<Lba> for u32 {
    type Error = core::num::TryFromIntError;
    #[inline]
    fn try_from(l: Lba) -> Result<u32, Self::Error> {
        u32::try_from(l.0)
    }
}

newtype! {
    /// FAT 클러스터 번호 (자료 영역은 2 부터 — [`ClusterNo::FIRST`])
    ClusterNo(u32)
}

impl ClusterNo {
    /// 자료 영역의 첫 클러스터 (FAT 의 0·1 번은 예약)
    pub const FIRST: Self = Self(2);

    /// 자료 영역 안 순번 (`n - 2`), 0·1 번이면 `None`
    #[inline]
    pub const fn data_index(self) -> Option<u32> {
        self.0.checked_sub(2)
    }
}

/// FAT12/16 클러스터 번호에서 (넓어지는 변환)
impl From<u16> for ClusterNo {
    #[inline]
    fn from(v: u16) -> Self {
        Self(u32::from(v))
    }
}

/// FAT12/16 칸으로 — 65536 이상이면 잘리므로 `TryFrom`
impl TryFrom<ClusterNo> for u16 {
    type Error = core::num::TryFromIntError;
    #[inline]
    fn try_from(c: ClusterNo) -> Result<u16, Self::Error> {
        u16::try_from(c.0)
    }
}


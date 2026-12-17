// made in Kim.T.W. 수정일 : 2026-12-03
//! SCSI 하드디스크(Gouda·MEGA-SCSI·WAVE-SCSI 의 ID 0): 이미지를 **통째로 메모리**에 올려 두고 동기 `SectorIo` 로 낸다.
//!
//! SPC(MB89352)·WD33C93 은 비동기 읽기를 기다릴 수 없어서(핸드오프 3bc/3bd) IDE 처럼 USB 에서 그때그때 읽을 수 없다.
//! 쓰기는 메모리에만 하고, 바뀐 64 KiB 조각을 [`Dirty`] 표에 적어 두었다가 끝낼 때 `usbmenu::scsi_write_back` 이 USB 파일에 제자리로 되돌려 쓴다.
//! 쓰기를 못 하는 길(펌웨어 USB)이면 장치가 쓰기 보호(`writable() == false` → WRITE PROTECTED)로 보인다.

use core::sync::atomic::{AtomicU64, Ordering};
use msx_core::ide::SectorIo;

/// 되돌려 쓰는 조각 크기 (서비스 한 요청의 최대 `io_boot::CH` 와 같음)
pub const CHUNK: usize = 64 << 10;
/// 메모리에 올릴 수 있는 이미지 최대 (바이트)
pub const MAX_BYTES: usize = 256 << 20;
/// 조각 수 최대
pub const MAX_CHUNKS: usize = MAX_BYTES / CHUNK;
/// 조각당 섹터 수
pub const CHUNK_SECTORS: u32 = (CHUNK / 512) as u32;

/// 바뀐 조각 표 (조각 하나 = 비트 하나). 쓰는 쪽(`ScsiDisk`)과 끝낼 때 읽는 쪽이 함께 본다.
pub struct Dirty {
    bits: [AtomicU64; MAX_CHUNKS / 64],
}

impl Dirty {
    pub const fn new() -> Self {
        Self {
            bits: [const { AtomicU64::new(0) }; MAX_CHUNKS / 64],
        }
    }

    pub fn mark(&self, chunk: usize) {
        if let Some(w) = self.bits.get(chunk / 64) {
            w.fetch_or(1 << (chunk % 64), Ordering::Relaxed);
        }
    }

    pub fn is_set(&self, chunk: usize) -> bool {
        self.bits
            .get(chunk / 64)
            .is_some_and(|w| w.load(Ordering::Relaxed) >> (chunk % 64) & 1 != 0)
    }

    /// 바뀐 조각 수
    pub fn count(&self) -> u32 {
        self.bits
            .iter()
            .map(|w| w.load(Ordering::Relaxed).count_ones())
            .sum()
    }
}

impl Default for Dirty {
    fn default() -> Self {
        Self::new()
    }
}

/// 메모리 위 SCSI 하드디스크 이미지 (`img` 는 섹터 수 × 512 바이트 이상)
pub struct ScsiDisk<'a> {
    img: &'a mut [u8],
    sectors: u32,
    write_ok: bool,
    dirty: &'a Dirty,
}

impl<'a> ScsiDisk<'a> {
    pub fn new(img: &'a mut [u8], sectors: u32, write_ok: bool, dirty: &'a Dirty) -> Self {
        let sectors = sectors.min((img.len() / 512).min(u32::MAX as usize) as u32);
        Self {
            img,
            sectors,
            write_ok,
            dirty,
        }
    }

    pub fn sectors(&self) -> u32 {
        self.sectors
    }
}

impl SectorIo for ScsiDisk<'_> {
    fn read(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        if !self.read_raw(lba, buf) {
            return false;
        }
        msx_core::ide::patch_old_image(lba, buf); // 9.0.23 hd_rd_cb: IDE·SCSI·묶음 하드 모두 같은 읽기 길
        true
    }

    fn read_raw(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        if lba >= self.sectors {
            return false;
        }
        let o = lba as usize * 512;
        buf.copy_from_slice(&self.img[o..o + 512]);
        true
    }

    fn write(&mut self, lba: u32, buf: &[u8; 512]) -> bool {
        if !self.write_ok || lba >= self.sectors {
            return false;
        }
        let o = lba as usize * 512;
        self.img[o..o + 512].copy_from_slice(buf);
        self.dirty.mark(lba as usize / CHUNK_SECTORS as usize);
        true
    }

    fn writable(&self) -> bool {
        self.write_ok
    }
}

/// 9.0.23 `fe.c` SPK_GOUDA: Novaxis BIOS 고침 (blueMSX 와 같은 두 곳). 16 KiB 롬만.
/// 1.59.64 판의 스택 어긋남을 고치고, 설정 메뉴가 부르는 `CALL F365h` 를 `IN A,(A8h) : NOP` 로 바꾼다.
pub fn patch_novaxis(rb: &mut [u8]) {
    const ID15964: [u8; 16] = [
        0x4B, 0x4D, 0x63, 0x73, 0x02, 0x01, 0x59, 0xB0, 0x34, 0x64, 0x00, 0x37, 0x00, 0x00, 0x00,
        0x00,
    ];
    const BUG: [u8; 5] = [0xC1, 0x16, 0x02, 0xC1, 0xC9];
    if rb.len() != 16384 {
        return;
    }
    if rb[0x3FF0..0x4000] == ID15964 && rb[0x91C..0x921] == BUG {
        rb[0x91F] = 0;
    }
    let mut i = 0;
    while i + 2 < 0x3FF0 {
        if rb[i] == 0xCD && rb[i + 1] == 0x65 && rb[i + 2] == 0xF3 {
            rb[i] = 0xDB;
            rb[i + 1] = 0xA8;
            rb[i + 2] = 0x00;
            i += 2;
        }
        i += 1;
    }
}


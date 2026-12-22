// made in Kim.T.W. 수정일 : 2026-12-22
//! USB 늘리기의 디스크 길 — 부팅 USB 의 **디스크 전체**를 펌웨어 BlockIo 로 읽고 쓴다 (9.0.23 `plat_grow_query`·`plat_grow_run`).
//!
//! 알고리즘은 `fs::grow`(첫 파티션은 건드리지 않고 남은 공간에 새 FAT32 를 만들어 복사·확인한 뒤 MBR 만 바꿈). 여기는 블록 읽기·쓰기 어댑터와 메모리만 맡는다.
//! 펌웨어 BlockIo 는 메인 코어 전용이라 메인 코어에서 막고 돈다 — 사용자가 창에서 확인한 일회성 정비 작업이고, 그동안 MSX 는 멈춘다(USB 쓰기와 같은 `blocking`).
//! 부팅 USB 를 IO 코어가 넘겨받은 길(`usbio`)에서는 펌웨어가 컨트롤러를 못 쓰므로 이 길이 없다 → 창이 "못 하는 USB" 로 알린다.

use fs::grow::{self, GrowObserver, GrowResult};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use fs::{BlockRead, BlockWrite, IoError};
use hal::BspToken;
use hal::uefi::SUCCESS;
use hal::uefi::blk::BlockDev;

/// 늘리기에 주는 메모리 (C 는 80 MiB). 앞 `BOUNCE` 는 BlockIo 가 좋아하는 정렬된 임시 버퍼, 나머지는 `fs::grow::run` 의 작업 칸
pub const MEM_BYTES: usize = 64 << 20;
/// 한 번에 읽고 쓰는 최대 바이트 (64 섹터)
const BOUNCE: usize = 64 * 512;

/// 펌웨어 BlockIo 한 장치를 `fs` 의 블록 읽기·쓰기로 (512 바이트 블록 장치만)
struct Disk<'a> {
    dev: BlockDev,
    t: &'a BspToken,
    bounce: &'a mut [u8],
}

impl BlockRead for Disk<'_> {
    fn read(&mut self, lba: u64, buf: &mut [u8]) -> Result<(), IoError> {
        if buf.is_empty() || !buf.len().is_multiple_of(512) || buf.len() > BOUNCE {
            return Err(IoError);
        }
        let tmp = &mut self.bounce[..buf.len()];
        if self.dev.read_sync(self.t, lba, tmp) != SUCCESS {
            return Err(IoError);
        }
        buf.copy_from_slice(tmp);
        Ok(())
    }
}

impl BlockWrite for Disk<'_> {
    fn write(&mut self, lba: u64, buf: &[u8]) -> Result<(), IoError> {
        if buf.is_empty() || !buf.len().is_multiple_of(512) || buf.len() > BOUNCE {
            return Err(IoError);
        }
        let tmp = &mut self.bounce[..buf.len()];
        tmp.copy_from_slice(buf);
        if self.dev.write_sync(self.t, lba, tmp) == SUCCESS {
            Ok(())
        } else {
            Err(IoError)
        }
    }

    fn flush(&mut self) -> Result<(), IoError> {
        if self.dev.flush_sync(self.t) == SUCCESS {
            Ok(())
        } else {
            Err(IoError)
        }
    }
}

/// 부팅 USB 디스크를 쓸 수 있는 채로 연다. 못 하면 `None` (펌웨어가 안 쥔 길·쓰기 보호·없음)
fn open<'a>(t: &'a BspToken, mem: &'a mut [u8]) -> Option<(Disk<'a>, &'a mut [u8])> {
    let dev = hal::uefi::blk::boot_disk(t)?;
    if dev.info.read_only || mem.len() < BOUNCE + grow::MIN_MEM {
        return None;
    }
    let (bounce, rest) = mem.split_at_mut(BOUNCE);
    Some((Disk { dev, t, bounce }, rest))
}

/// 늘릴 수 있는 USB 인가: 있으면 (원래 파티션 바이트, 디스크 전체 바이트) — 9.0.23 `plat_grow_query`
pub fn query(t: &BspToken, mem: &mut [u8]) -> Option<(u64, u64)> {
    let (mut d, _) = open(t, mem)?;
    let ps = grow::part_sectors(&mut d)?;
    Some((ps * 512, (d.dev.info.last_block + 1) * 512))
}

/// 부팅 때 (USB 넘겨받기 전) 읽어 둔 (원래 파티션 바이트, 디스크 바이트) — 0 = 모름
static SIZES: [AtomicU64; 2] = [AtomicU64::new(0), AtomicU64::new(0)];
/// 1 = 바로 늘리기로 켜진 부팅 (한 번 쓰면 0)
static START_NOW: AtomicBool = AtomicBool::new(false);
/// 안 늘린 USB 를 이번에 켠 뒤 이미 물었는가 (기종을 바꿔 다시 켤 때 또 묻지 않게)
static ASKED: AtomicBool = AtomicBool::new(false);

/// 부팅 때 한 번: 크기를 읽어 둔다. 펌웨어가 USB 를 못 다루면(넘겨받은 뒤) 그대로 둔다
pub fn peek(t: &BspToken, start_now: bool) {
    START_NOW.store(start_now, Relaxed);
    let Some(dev) = hal::uefi::blk::boot_disk(t) else { return };
    if dev.info.read_only {
        return;
    }
    let Some(bounce) = hal::uefi::alloc_pages(t, 4096, false) else { return };
    let mut d = Disk { dev, t, bounce };
    if let Some(ps) = grow::part_sectors(&mut d) {
        SIZES[0].store(ps * 512, Relaxed);
        SIZES[1].store((d.dev.info.last_block + 1) * 512, Relaxed);
    }
}

/// [`peek`] 가 읽어 둔 크기
pub fn sizes() -> Option<(u64, u64)> {
    let (p, d) = (SIZES[0].load(Relaxed), SIZES[1].load(Relaxed));
    (d != 0).then_some((p, d))
}

/// 안 늘린 USB 라 창을 저절로 띄울 때인가 (켠 뒤 한 번만 참)
pub fn take_ask() -> bool {
    sizes().is_some_and(|(p, d)| grow::worth(p / 512, d / 512)) && !ASKED.swap(true, Relaxed)
}

/// 바로 늘리기 부팅인가 (한 번만 참)
pub fn take_start_now() -> bool {
    START_NOW.swap(false, Relaxed)
}

/// 늘린다 (끝나면 장치 캐시를 비움). `Done`·`Unsure` 이면 부른 쪽이 이후 USB 쓰기를 모두 막아야 한다 — 펌웨어 FAT 가 옛 FAT 를 기억해 새 파일 시스템 위에 덮기 때문
pub fn run<O: GrowObserver>(t: &BspToken, mem: &mut [u8], obs: &mut O) -> GrowResult {
    let Some((mut d, rest)) = open(t, mem) else {
        return GrowResult::Failed("cannot open the boot disk");
    };
    let sectors = d.dev.info.last_block + 1;
    let r = grow::run(&mut d, sectors, rest, obs);
    let _ = d.flush();
    crate::bootlog::diag_note(format_args!(
        "usb grow: disk {sectors} sectors, work memory {} KiB, result {r:?}",
        rest.len() >> 10
    ));
    r
}

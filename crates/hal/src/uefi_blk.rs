// made in Kim.T.W. 수정일 : 2026-12-22
//! 펌웨어 블록 장치(저장장치) 경계 — `EFI_BLOCK_IO`(막는 읽기)·`EFI_BLOCK_IO2`(안 막는 읽기) (기획안 §2-1 ④ 길 A′).
//!
//! - 모든 함수는 [`BspToken`]이 필요하다(펌웨어는 메인 코어 전용).
//! - **쓰기 함수는 일부러 만들지 않았다**(조사 단계 — USB 파일을 망가뜨릴 위험 0). 쓰기는 길을 정한 뒤 따로 설계한다.

use super::{Event, Guid, SUCCESS, Status, bs_fn};
use crate::BspToken;
use core::ffi::c_void;

const BS_FREE_POOL: usize = 6;
const BS_CLOSE_EVENT: usize = 11;
const BS_CHECK_EVENT: usize = 12;
const BS_HANDLE_PROTOCOL: usize = 16;
const BS_LOCATE_HANDLE_BUFFER: usize = 36;

const BLOCK_IO_GUID: Guid = Guid(0x964e_5b21, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const BLOCK_IO2_GUID: Guid = Guid(0xa77b_2472, 0xe282, 0x4e9f, [0xa2, 0x45, 0xc2, 0xc0, 0xe2, 0x7b, 0xbc, 0xc1]);
const DISK_IO2_GUID: Guid = Guid(0x151c_8eae, 0x7f2c, 0x472c, [0x9e, 0x54, 0x98, 0x28, 0x19, 0x4f, 0x6a, 0x88]);
const DEVICE_PATH_GUID: Guid = Guid(0x0957_6e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

/// 규격상 "아직 안 끝남" 상태(CheckEvent).
pub const NOT_READY: Status = (1usize << 63) | 6;

#[repr(C)]
struct Media {
    media_id: u32,
    removable: u8,
    present: u8,
    logical_partition: u8,
    read_only: u8,
    write_caching: u8,
    block_size: u32,
    io_align: u32,
    last_block: u64,
}

#[repr(C)]
struct BlockIo {
    revision: u64,
    media: *const Media,
    reset: *const c_void,
    read_blocks: extern "efiapi" fn(this: *mut BlockIo, media_id: u32, lba: u64, size: usize, buf: *mut c_void) -> Status,
    write_blocks: extern "efiapi" fn(this: *mut BlockIo, media_id: u32, lba: u64, size: usize, buf: *const c_void) -> Status,
    flush_blocks: extern "efiapi" fn(this: *mut BlockIo) -> Status,
}

/// `EFI_BLOCK_IO2_TOKEN`.
#[repr(C)]
struct Token {
    event: Event,
    status: Status,
}

#[repr(C)]
struct BlockIo2 {
    media: *const Media,
    reset: *const c_void,
    read_blocks_ex: extern "efiapi" fn(this: *mut BlockIo2, media_id: u32, lba: u64, token: *mut Token, size: usize, buf: *mut c_void) -> Status,
    write_blocks_ex: *const c_void,
    flush_blocks_ex: *const c_void,
}

/// 장치가 붙은 길.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bus {
    Usb,
    Nvme,
    Sata,
    Scsi,
    Other,
}

/// 블록 장치 정보.
#[derive(Debug, Clone, Copy)]
pub struct BlockInfo {
    pub bus: Bus,
    pub removable: bool,
    pub present: bool,
    /// 파티션(디스크 전체가 아님)
    pub partition: bool,
    pub read_only: bool,
    pub block_size: u32,
    pub io_align: u32,
    pub last_block: u64,
    pub media_id: u32,
    /// 안 막는 블록 읽기(`EFI_BLOCK_IO2`)가 있는지
    pub has_bio2: bool,
    /// 안 막는 바이트 단위 읽기(`EFI_DISK_IO2`)가 있는지
    pub has_dio2: bool,
}

impl BlockInfo {
    /// 크기(MiB).
    pub fn size_mib(&self) -> u64 {
        (self.last_block + 1).saturating_mul(u64::from(self.block_size)) >> 20
    }
}

/// 블록 장치 하나.
#[derive(Clone, Copy)]
pub struct BlockDev {
    /// 펌웨어 손잡이 (장치 경로로 어느 컨트롤러 밑인지 볼 때)
    pub handle: *mut c_void,
    bio: *mut BlockIo,
    bio2: *mut BlockIo2,
    pub info: BlockInfo,
}

fn handle_protocol(t: &BspToken, h: *mut c_void, g: &Guid) -> *mut c_void {
    // SAFETY: HandleProtocol 함수 모양은 규격대로.
    let f: extern "efiapi" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_HANDLE_PROTOCOL)) };
    let mut p: *mut c_void = core::ptr::null_mut();
    if f(h, g, &mut p) == SUCCESS { p } else { core::ptr::null_mut() }
}

/// 장치 경로를 따라가며 어떤 길(USB·NVMe…)에 붙었는지 본다.
fn bus_of(t: &BspToken, h: *mut c_void) -> Bus {
    let mut p = handle_protocol(t, h, &DEVICE_PATH_GUID) as *const u8;
    if p.is_null() {
        return Bus::Other;
    }
    let mut bus = Bus::Other;
    for _ in 0..64 {
        // SAFETY: 펌웨어가 준 장치 경로. 노드 머리(종류·하위 종류·길이 2바이트)를 읽고 길이만큼 넘어간다.
        let (ty, sub, len) = unsafe { (*p, *p.add(1), u16::from_le_bytes([*p.add(2), *p.add(3)])) };
        if ty == 0x7f || len < 4 {
            break;
        }
        if ty == 0x03 {
            bus = match sub {
                0x05 | 0x0f | 0x10 => return Bus::Usb, // USB, USB class, USB WWID
                0x17 => Bus::Nvme,
                0x12 => Bus::Sata,
                0x02 => Bus::Scsi,
                _ => bus,
            };
        }
        // SAFETY: 같은 장치 경로 안에서 다음 노드로.
        p = unsafe { p.add(usize::from(len)) };
    }
    bus
}

/// 블록 장치를 모두 찾아 `out`에 채우고 개수를 돌려준다(넘치면 앞에서부터).
pub fn block_devices(t: &BspToken, out: &mut [Option<BlockDev>]) -> usize {
    // SAFETY: LocateHandleBuffer 함수 모양은 규격대로. 검색 방식 2 = ByProtocol.
    let f: extern "efiapi" fn(u32, *const Guid, *const c_void, *mut usize, *mut *mut *mut c_void) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_LOCATE_HANDLE_BUFFER)) };
    let (mut n, mut hs): (usize, *mut *mut c_void) = (0, core::ptr::null_mut());
    if f(2, &BLOCK_IO_GUID, core::ptr::null(), &mut n, &mut hs) != SUCCESS || hs.is_null() {
        return 0;
    }
    let mut k = 0;
    for i in 0..n {
        if k >= out.len() {
            break;
        }
        // SAFETY: 펌웨어가 준 손잡이 배열(n개).
        let h = unsafe { *hs.add(i) };
        let bio = handle_protocol(t, h, &BLOCK_IO_GUID) as *mut BlockIo;
        if bio.is_null() {
            continue;
        }
        // SAFETY: 펌웨어가 준 BlockIo 와 그 Media.
        let m = unsafe { &*(*bio).media };
        let bio2 = handle_protocol(t, h, &BLOCK_IO2_GUID) as *mut BlockIo2;
        let info = BlockInfo {
            bus: bus_of(t, h),
            removable: m.removable != 0,
            present: m.present != 0,
            partition: m.logical_partition != 0,
            read_only: m.read_only != 0,
            block_size: m.block_size,
            io_align: m.io_align,
            last_block: m.last_block,
            media_id: m.media_id,
            has_bio2: !bio2.is_null(),
            has_dio2: !handle_protocol(t, h, &DISK_IO2_GUID).is_null(),
        };
        out[k] = Some(BlockDev { handle: h, bio, bio2, info });
        k += 1;
    }
    // SAFETY: FreePool 함수 모양은 규격대로. LocateHandleBuffer 가 잡은 배열을 돌려준다.
    let free: extern "efiapi" fn(*mut c_void) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_FREE_POOL)) };
    free(hs as *mut c_void);
    k
}

/// 장치 경로 한 개의 바이트 (끝 노드는 뺌). 못 얻거나 깨졌으면 `None`
fn device_path<'a>(t: &BspToken, h: *mut c_void) -> Option<&'a [u8]> {
    let p = handle_protocol(t, h, &DEVICE_PATH_GUID) as *const u8;
    if p.is_null() {
        return None;
    }
    let mut n = 0usize;
    for _ in 0..64 {
        // SAFETY: 펌웨어가 준 장치 경로 — 노드 머리(종류·하위 종류·길이 2바이트)를 읽고 길이만큼 넘어간다.
        let (ty, sub, len) = unsafe { (*p.add(n), *p.add(n + 1), usize::from(u16::from_le_bytes([*p.add(n + 2), *p.add(n + 3)]))) };
        if ty == 0x7f && sub == 0xff {
            // SAFETY: 위에서 따라온 n 바이트는 모두 이 경로 안이다.
            return Some(unsafe { core::slice::from_raw_parts(p, n) });
        }
        if len < 4 {
            return None;
        }
        n += len;
    }
    None
}

/// 부팅 USB 의 디스크 전체 블록 장치 (C `find_boot_disk`): 이 프로그램이 실린 파티션의 장치 경로가 앞부분인 "파티션이 아닌" 장치.
/// 파티션 표가 없는 USB(릴리스 img 를 그대로 구운 것)는 부팅 장치가 곧 디스크 전체라 경로가 똑같다 — 그것도 받는다.
/// 512 바이트 블록만 받는다. 없으면 `None`.
pub fn boot_disk(t: &BspToken) -> Option<BlockDev> {
    let boot = super::file::boot_device_handle(t)?;
    let pdp = device_path(t, boot)?;
    let mut devs: [Option<BlockDev>; 32] = [None; 32];
    let n = block_devices(t, &mut devs);
    devs[..n].iter().flatten().copied().find(|d| {
        d.info.present
            && !d.info.partition
            && d.info.block_size == 512
            && device_path(t, d.handle).is_some_and(|dp| !dp.is_empty() && pdp.starts_with(dp))
    })
}

/// 진행 중인 안 막는 읽기 하나. [`AsyncRead::poll`]이 완료를 알려 줄 때까지 버퍼를 건드리면 안 된다.
pub struct AsyncRead {
    token: Token,
}

impl Default for AsyncRead {
    fn default() -> Self {
        Self { token: Token { event: core::ptr::null_mut(), status: SUCCESS } }
    }
}

impl BlockDev {
    /// 막는 읽기(`ReadBlocks`): 끝날 때까지 돌아오지 않는다.
    pub fn read_sync(&self, _t: &BspToken, lba: u64, buf: &mut [u8]) -> Status {
        // SAFETY: 펌웨어가 준 BlockIo, 버퍼는 이 호출 동안 유효.
        unsafe { ((*self.bio).read_blocks)(self.bio, self.info.media_id, lba, buf.len(), buf.as_mut_ptr() as *mut c_void) }
    }

    /// 막는 쓰기(`WriteBlocks`): 끝날 때까지 돌아오지 않는다. 쓰기 보호 장치면 펌웨어가 `WRITE_PROTECTED` 를 돌려준다(여기서도 미리 거절).
    pub fn write_sync(&self, _t: &BspToken, lba: u64, buf: &[u8]) -> Status {
        if self.info.read_only {
            return (1usize << 63) | 8; // EFI_WRITE_PROTECTED
        }
        // SAFETY: 펌웨어가 준 BlockIo, 버퍼는 이 호출 동안 유효.
        unsafe { ((*self.bio).write_blocks)(self.bio, self.info.media_id, lba, buf.len(), buf.as_ptr() as *const c_void) }
    }

    /// 장치 쓰기 캐시를 비운다(`FlushBlocks`)
    pub fn flush_sync(&self, _t: &BspToken) -> Status {
        // SAFETY: 펌웨어가 준 BlockIo.
        unsafe { ((*self.bio).flush_blocks)(self.bio) }
    }

    /// 안 막는 읽기(`ReadBlocksEx`)를 건다. `BLOCK_IO2`가 없으면 `None`.
    ///
    /// # Safety
    /// `buf`와 `req`는 [`AsyncRead::poll`]이 완료(`Some`)를 줄 때까지 살아 있고 움직이지 않아야 한다
    /// (펌웨어·장치가 그 사이에 버퍼에 쓴다). 완료 전에 버리면 메모리가 망가질 수 있다.
    pub unsafe fn read_async(&self, t: &BspToken, lba: u64, buf: *mut u8, len: usize, req: &mut AsyncRead) -> Option<Status> {
        if self.bio2.is_null() {
            return None;
        }
        // SAFETY: CreateEvent 함수 모양은 규격대로. 종류 0(알림 없음) — CheckEvent 로 완료를 본다.
        let ce: extern "efiapi" fn(u32, usize, *const c_void, *const c_void, *mut Event) -> Status =
            unsafe { core::mem::transmute(bs_fn(t, super::BS_CREATE_EVENT)) };
        req.token = Token { event: core::ptr::null_mut(), status: SUCCESS };
        let s = ce(0, 8, core::ptr::null(), core::ptr::null(), &mut req.token.event);
        if s != SUCCESS {
            return Some(s);
        }
        // SAFETY: 호출자 약속(버퍼·토큰 수명), 펌웨어가 준 BlockIo2.
        Some(unsafe { ((*self.bio2).read_blocks_ex)(self.bio2, self.info.media_id, lba, &mut req.token, len, buf as *mut c_void) })
    }
}

impl AsyncRead {
    /// 끝났으면 `Some(결과)`, 아직이면 `None`. 끝나면 이벤트를 닫는다.
    pub fn poll(&mut self, t: &BspToken) -> Option<Status> {
        if self.token.event.is_null() {
            return Some(self.token.status);
        }
        // SAFETY: CheckEvent 함수 모양은 규격대로.
        let check: extern "efiapi" fn(Event) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_CHECK_EVENT)) };
        if check(self.token.event) == NOT_READY {
            return None;
        }
        // SAFETY: CloseEvent 함수 모양은 규격대로.
        let close: extern "efiapi" fn(Event) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_CLOSE_EVENT)) };
        close(self.token.event);
        self.token.event = core::ptr::null_mut();
        Some(self.token.status)
    }
}

// made in Kim.T.W. 수정일 : 2026-12-18
//! 펌웨어 버스 경계 — PCI 장치(`EFI_PCI_IO`)·펌웨어 USB 장치(`EFI_USB_IO`)·장치 경로 (IO1-0 조사용, **읽기만**).
//!
//! 조사 함수는 읽기만 한다. 컨트롤러를 넘겨받을 때만 쓰는 함수(펌웨어 드라이버 떼기·다시 붙이기, 버스 마스터 켜기,
//! DMA 버퍼 잡기)는 "넘겨받기 (IO1-1)" 절에 따로 모아 두었다.

use super::{Guid, SUCCESS, Status, bs_fn};
use crate::BspToken;
use core::ffi::c_void;

const BS_FREE_POOL: usize = 6;
const BS_HANDLE_PROTOCOL: usize = 16;
const BS_LOCATE_HANDLE_BUFFER: usize = 36;

const PCI_IO_GUID: Guid = Guid(0x4cf5_b200, 0x68b8, 0x4ca5, [0x9e, 0xec, 0xb2, 0x3e, 0x3f, 0x50, 0x02, 0x9a]);
const USB_IO_GUID: Guid = Guid(0x2b2f_68d6, 0x0cd2, 0x44cf, [0x8e, 0x8b, 0xbb, 0xa2, 0x0b, 0x1b, 0x5b, 0x75]);
const DEVICE_PATH_GUID: Guid = Guid(0x0957_6e91, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

/// 손잡이(펌웨어 handle).
pub type Handle = *mut c_void;

pub(super) fn handle_protocol(t: &BspToken, h: Handle, g: &Guid) -> *mut c_void {
    // SAFETY: HandleProtocol 함수 모양은 규격대로.
    let f: extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_HANDLE_PROTOCOL)) };
    let mut p: *mut c_void = core::ptr::null_mut();
    if f(h, g, &mut p) == SUCCESS { p } else { core::ptr::null_mut() }
}

/// 프로토콜 `g`를 가진 손잡이들을 `out`에 채운다(넘치면 앞에서부터). 개수를 돌려준다.
pub(super) fn handles_with(t: &BspToken, g: &Guid, out: &mut [Handle]) -> usize {
    // SAFETY: LocateHandleBuffer 함수 모양은 규격대로. 검색 방식 2 = ByProtocol.
    let f: extern "efiapi" fn(u32, *const Guid, *const c_void, *mut usize, *mut *mut Handle) -> Status =
        unsafe { core::mem::transmute(bs_fn(t, BS_LOCATE_HANDLE_BUFFER)) };
    let (mut n, mut hs): (usize, *mut Handle) = (0, core::ptr::null_mut());
    if f(2, g, core::ptr::null(), &mut n, &mut hs) != SUCCESS || hs.is_null() {
        return 0;
    }
    let k = n.min(out.len());
    for (i, o) in out.iter_mut().enumerate().take(k) {
        // SAFETY: 펌웨어가 준 손잡이 배열(n개).
        *o = unsafe { *hs.add(i) };
    }
    // SAFETY: FreePool 함수 모양은 규격대로.
    let free: extern "efiapi" fn(*mut c_void) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_FREE_POOL)) };
    free(hs as *mut c_void);
    k
}

/// 손잡이의 장치 경로 바이트(끝 표시 노드는 뺌). 없으면 빈 조각.
pub fn device_path(t: &BspToken, h: Handle) -> &'static [u8] {
    let p = handle_protocol(t, h, &DEVICE_PATH_GUID) as *const u8;
    if p.is_null() {
        return &[];
    }
    let mut len = 0usize;
    for _ in 0..64 {
        // SAFETY: 펌웨어가 준 장치 경로(노드 머리 4바이트 + 길이만큼). 끝 노드(0x7f)에서 멈춘다.
        let (ty, l) = unsafe { (*p.add(len), u16::from_le_bytes([*p.add(len + 2), *p.add(len + 3)])) };
        if ty == 0x7f || l < 4 {
            break;
        }
        len += usize::from(l);
    }
    // SAFETY: 위에서 센 길이만큼은 펌웨어 장치 경로 안이다. 장치 경로는 부팅 서비스 동안 유지된다.
    unsafe { core::slice::from_raw_parts(p, len) }
}

/// `child`의 장치 경로가 `parent` 밑에 있는지(바이트 앞부분이 같은지).
pub fn path_is_under(child: &[u8], parent: &[u8]) -> bool {
    !parent.is_empty() && child.len() > parent.len() && child.starts_with(parent)
}

// ---------------------------------------------------------------- PCI
#[repr(C)]
struct PciIo {
    poll_mem: *const c_void,
    poll_io: *const c_void,
    mem_read: extern "efiapi" fn(this: *mut PciIo, width: u32, bar: u8, offset: u64, count: usize, buf: *mut c_void) -> Status,
    mem_write: *const c_void,
    io_read: *const c_void,
    io_write: *const c_void,
    pci_read: extern "efiapi" fn(this: *mut PciIo, width: u32, offset: u32, count: usize, buf: *mut c_void) -> Status,
    pci_write: extern "efiapi" fn(this: *mut PciIo, width: u32, offset: u32, count: usize, buf: *mut c_void) -> Status,
    copy_mem: *const c_void,
    map: extern "efiapi" fn(this: *mut PciIo, op: u32, host: *mut c_void, bytes: *mut usize, dev: *mut u64, mapping: *mut *mut c_void) -> Status,
    unmap: extern "efiapi" fn(this: *mut PciIo, mapping: *mut c_void) -> Status,
    allocate_buffer: extern "efiapi" fn(this: *mut PciIo, ty: u32, mem_type: u32, pages: usize, host: *mut *mut c_void, attrs: u64) -> Status,
    free_buffer: extern "efiapi" fn(this: *mut PciIo, pages: usize, host: *mut c_void) -> Status,
    flush: *const c_void,
    get_location: extern "efiapi" fn(this: *mut PciIo, seg: *mut usize, bus: *mut usize, dev: *mut usize, func: *mut usize) -> Status,
    attributes: extern "efiapi" fn(this: *mut PciIo, op: u32, attrs: u64, result: *mut u64) -> Status,
}
const ATTR_OP_ENABLE: u32 = 2;
const ATTR_MEMORY: u64 = 0x0200;
const ATTR_BUS_MASTER: u64 = 0x0400;
/// Map: 장치와 CPU 가 같이 쓰는 버퍼(BusMasterCommonBuffer).
const MAP_COMMON_BUFFER: u32 = 2;
/// [`PciDev::alloc_common`] 이 `Map` 이 일부만 허락했을 때 돌려주는 값 (UEFI 상태 코드가 아닌 우리 표식, 오류 비트 + 0x7F)
pub const ALLOC_COMMON_SHORT: Status = 0x8000_0000_0000_007F;
const BS_CONNECT_CONTROLLER: usize = 30;
const BS_DISCONNECT_CONTROLLER: usize = 31;
const WIDTH_U8: u32 = 0;
const WIDTH_U16: u32 = 1;
const WIDTH_U32: u32 = 2;
/// `DisconnectController` 가 "붙은 드라이버가 없음" 으로 돌려주는 값(`EFI_NOT_FOUND`) — 펌웨어가 안 쓰는 장치는 이 값이어도 넘겨받을 수 있다.
pub const STATUS_NOT_FOUND: Status = 0x8000_0000_0000_000E;

/// PCI 장치 하나(펌웨어 `EFI_PCI_IO`).
#[derive(Clone, Copy)]
pub struct PciDev {
    io: *mut PciIo,
    pub handle: Handle,
    pub seg: usize,
    pub bus: usize,
    pub dev: usize,
    pub func: usize,
    pub vendor: u16,
    pub device: u16,
    /// (기본 분류, 하위 분류, 프로그래밍 방식) — USB 컨트롤러 = (0x0C, 0x03, 0x00 UHCI / 0x10 OHCI / 0x20 EHCI / 0x30 xHCI)
    pub class: (u8, u8, u8),
}

/// PCI 장치를 모두 찾는다(넘치면 앞에서부터).
pub fn pci_devices(t: &BspToken, out: &mut [Option<PciDev>]) -> usize {
    let mut hs = [core::ptr::null_mut(); 256];
    let n = handles_with(t, &PCI_IO_GUID, &mut hs);
    let mut k = 0;
    for &h in &hs[..n] {
        if k >= out.len() {
            break;
        }
        let io = handle_protocol(t, h, &PCI_IO_GUID) as *mut PciIo;
        if io.is_null() {
            continue;
        }
        let (mut seg, mut bus, mut dev, mut func) = (0, 0, 0, 0);
        // SAFETY: 펌웨어가 준 PciIo.
        unsafe { ((*io).get_location)(io, &mut seg, &mut bus, &mut dev, &mut func) };
        let mut id = [0u32; 3];
        // SAFETY: 설정 공간 앞 12바이트(제조사·장치·분류) 읽기.
        let s = unsafe { ((*io).pci_read)(io, WIDTH_U32, 0, 3, id.as_mut_ptr() as *mut c_void) };
        if s != SUCCESS {
            continue;
        }
        let c = id[2];
        out[k] = Some(PciDev {
            io,
            handle: h,
            seg,
            bus,
            dev,
            func,
            vendor: id[0] as u16,
            device: (id[0] >> 16) as u16,
            class: ((c >> 24) as u8, (c >> 16) as u8, (c >> 8) as u8),
        });
        k += 1;
    }
    k
}

impl PciDev {
    /// BAR `bar`의 `offset`에서 32비트 하나 읽기(메모리 공간). 실패하면 `None`.
    pub fn mem_read32(&self, _t: &BspToken, bar: u8, offset: u64) -> Option<u32> {
        let mut v = 0u32;
        // SAFETY: 펌웨어가 준 PciIo, 4바이트 읽기.
        let s = unsafe { ((*self.io).mem_read)(self.io, WIDTH_U32, bar, offset, 1, &mut v as *mut u32 as *mut c_void) };
        (s == SUCCESS).then_some(v)
    }

    /// 설정 공간 `offset`에서 32비트 하나 읽기.
    pub fn cfg_read32(&self, _t: &BspToken, offset: u32) -> Option<u32> {
        let mut v = 0u32;
        // SAFETY: 위와 같음.
        let s = unsafe { ((*self.io).pci_read)(self.io, WIDTH_U32, offset, 1, &mut v as *mut u32 as *mut c_void) };
        (s == SUCCESS).then_some(v)
    }

    /// 설정 공간 `offset`에 32비트 하나 쓰기(Intel xHCI 포트 전환 레지스터 등). 성공하면 `true`.
    pub fn cfg_write32(&self, _t: &BspToken, offset: u32, value: u32) -> bool {
        let mut v = value;
        // SAFETY: 위와 같음.
        let s = unsafe { ((*self.io).pci_write)(self.io, WIDTH_U32, offset, 1, &mut v as *mut u32 as *mut c_void) };
        s == SUCCESS
    }

    pub fn is_usb_controller(&self) -> bool {
        self.class.0 == 0x0C && self.class.1 == 0x03
    }

    /// 네트워크 컨트롤러(기본 분류 0x02)인가 — 이더넷은 하위 분류 0x00
    pub fn is_network(&self) -> bool {
        self.class.0 == 0x02
    }

    /// 설정 공간 `offset`(2 의 배수)에서 16비트 하나 읽기.
    pub fn cfg_read16(&self, t: &BspToken, offset: u32) -> Option<u16> {
        let v = self.cfg_read32(t, offset & !3)?;
        Some((v >> ((offset & 2) * 8)) as u16)
    }

    /// 설정 공간 `offset`(2 의 배수)에 16비트 하나 쓰기(옆 16비트는 건드리지 않음 — 명령/상태 쌍에서 상태의 쓰면-지우기 비트를 안 지우려고 16비트로 쓴다).
    pub fn cfg_write16(&self, _t: &BspToken, offset: u32, value: u16) -> bool {
        let mut v = value;
        // SAFETY: 펌웨어가 준 PciIo, 2바이트 쓰기.
        let s = unsafe { ((*self.io).pci_write)(self.io, WIDTH_U16, offset, 1, &mut v as *mut u16 as *mut c_void) };
        s == SUCCESS
    }

    /// 설정 공간 `offset`에서 8비트 하나 읽기.
    pub fn cfg_read8(&self, _t: &BspToken, offset: u32) -> Option<u8> {
        let mut v = 0u8;
        // SAFETY: 펌웨어가 준 PciIo, 1바이트 읽기.
        let s = unsafe { ((*self.io).pci_read)(self.io, WIDTH_U8, offset, 1, &mut v as *mut u8 as *mut c_void) };
        (s == SUCCESS).then_some(v)
    }

    /// 개정 번호(설정 공간 0x08 의 아래 바이트)
    pub fn revision(&self, t: &BspToken) -> u8 {
        self.cfg_read8(t, 0x08).unwrap_or(0)
    }

    /// 하위 장치(서브시스템) 번호: (제조사, 장치)
    pub fn subsystem(&self, t: &BspToken) -> (u16, u16) {
        let v = self.cfg_read32(t, 0x2C).unwrap_or(0);
        (v as u16, (v >> 16) as u16)
    }

    /// BAR `idx`(0~5) 해석. 아직 주소가 안 정해졌거나(0) 범위 밖이면 `None`. 64비트 메모리 BAR 는 위 32비트(`idx + 1`)까지 읽는다.
    pub fn bar(&self, t: &BspToken, idx: u8) -> Option<Bar> {
        if idx > 5 {
            return None;
        }
        let lo = self.cfg_read32(t, 0x10 + 4 * u32::from(idx))?;
        let hi = if lo & 1 == 0 && (lo >> 1) & 3 == 2 && idx < 5 { self.cfg_read32(t, 0x14 + 4 * u32::from(idx))? } else { 0 };
        decode_bar(lo, hi)
    }

    /// 설정 공간의 기능 목록에서 `id` 인 항목의 위치(설정 공간 바이트 번호). 없으면 `None`.
    pub fn find_capability(&self, t: &BspToken, id: u8) -> Option<u32> {
        walk_caps(|o| self.cfg_read32(t, o), id)
    }

    /// 명령 레지스터(0x04)의 비트를 켜고(`set`) 끈다(`clear`). 성공하면 `true`.
    pub fn update_command(&self, t: &BspToken, set: u16, clear: u16) -> bool {
        let Some(c) = self.cfg_read16(t, 0x04) else { return false };
        self.cfg_write16(t, 0x04, (c | set) & !clear)
    }

    /// 폴링으로만 쓸 장치용: 장치의 인터럽트를 끈다 — 명령 레지스터의 INTx 끄기(비트 10) + MSI·MSI-X 켜기 비트 지우기.
    /// 펌웨어는 보통 MSI 를 켜지 않지만 이전 운영체제·부팅 관리자가 켜 둔 채로 넘어온 경우를 막는다.
    pub fn disable_interrupts(&self, t: &BspToken) {
        self.update_command(t, CMD_INTX_DISABLE, 0);
        if let Some(c) = self.find_capability(t, CAP_MSI)
            && let Some(ctl) = self.cfg_read16(t, c + 2)
        {
            self.cfg_write16(t, c + 2, ctl & !1);
        }
        if let Some(c) = self.find_capability(t, CAP_MSIX)
            && let Some(ctl) = self.cfg_read16(t, c + 2)
        {
            self.cfg_write16(t, c + 2, ctl & !0x8000);
        }
    }

    /// PCIe 링크 제어의 ASPM(L0s·L1)·CLKREQ 를 끈다(Realtek 랜은 ASPM 이 켜져 있으면 수신이 멎는 일이 있어 BSD·Linux 드라이버도 끔).
    /// PCIe 기능이 없으면(옛 PCI) 아무것도 안 한다. 끈 값을 돌려준다(없으면 `None`).
    pub fn disable_aspm(&self, t: &BspToken) -> Option<u16> {
        let c = self.find_capability(t, CAP_PCIE)?;
        let lc = self.cfg_read16(t, c + 0x10)?;
        let nv = lc & !(LNKCTL_ASPM | LNKCTL_CLKREQ);
        if nv != lc {
            self.cfg_write16(t, c + 0x10, nv);
        }
        Some(nv)
    }
}

/// 명령 레지스터: INTx 끄기
pub const CMD_INTX_DISABLE: u16 = 1 << 10;
/// 기능 목록 번호: MSI·PCI Express·MSI-X
pub const CAP_MSI: u8 = 0x05;
pub const CAP_PCIE: u8 = 0x10;
pub const CAP_MSIX: u8 = 0x11;
/// PCIe 링크 제어: ASPM 허용(아래 2비트)·CLKREQ 켜기(비트 8)
const LNKCTL_ASPM: u16 = 0x0003;
const LNKCTL_CLKREQ: u16 = 0x0100;

pub use crate::pci_core::{Bar, decode_bar, walk_caps};

// ---------------------------------------------------------------- 넘겨받기 (IO1-1)
/// 장치와 CPU 가 같이 쓰는 DMA 버퍼(4 GiB 아래, 4 KiB 정렬, 0 으로 채움). 장치 주소는 펌웨어 `Map`이 준 값이라
/// IOMMU(DMA 보호)가 켜진 PC 에서도 맞다. 읽기·쓰기는 volatile(장치가 바꾸는 메모리).
pub struct DmaBuf {
    io: *mut PciIo,
    host: *mut u8,
    /// 장치가 보는 주소
    pub dev: u64,
    len: usize,
    pages: usize,
    mapping: *mut c_void,
}

impl DmaBuf {
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    /// 버퍼 안 `off`의 장치 주소.
    pub fn dev_at(&self, off: usize) -> u64 {
        self.dev + off as u64
    }
    fn check(&self, off: usize, n: usize) {
        assert!(off + n <= self.len, "DmaBuf out of range");
    }
    pub fn read32(&self, off: usize) -> u32 {
        self.check(off, 4);
        // SAFETY: 범위 안. 장치가 바꾸므로 volatile.
        unsafe { core::ptr::read_volatile(self.host.add(off) as *const u32) }
    }
    pub fn write32(&self, off: usize, v: u32) {
        self.check(off, 4);
        // SAFETY: 위와 같음.
        unsafe { core::ptr::write_volatile(self.host.add(off) as *mut u32, v) }
    }
    pub fn read64(&self, off: usize) -> u64 {
        self.check(off, 8);
        // SAFETY: 위와 같음.
        unsafe { core::ptr::read_volatile(self.host.add(off) as *const u64) }
    }
    pub fn write64(&self, off: usize, v: u64) {
        self.check(off, 8);
        // SAFETY: 위와 같음.
        unsafe { core::ptr::write_volatile(self.host.add(off) as *mut u64, v) }
    }
    /// `off`부터 `out.len()`바이트를 복사해 온다(장치가 쓴 데이터 읽기).
    /// 가운데는 8 바이트씩 읽는다 — 캐시 안 되는 DMA 메모리는 읽기 한 번이 비싸서 바이트씩이면 4 KiB 에 수 ms (2026-12-18 AC 3165 `IWL7.slow` 6 ms)
    pub fn read_bytes(&self, off: usize, out: &mut [u8]) {
        self.check(off, out.len());
        let n = out.len();
        let mut i = 0;
        while i < n && !(self.host as usize + off + i).is_multiple_of(8) {
            // SAFETY: 범위 안.
            out[i] = unsafe { core::ptr::read_volatile(self.host.add(off + i)) };
            i += 1;
        }
        while i + 8 <= n {
            // SAFETY: 범위 안, 8 바이트 맞춤.
            let v = unsafe { core::ptr::read_volatile(self.host.add(off + i) as *const u64) };
            out[i..i + 8].copy_from_slice(&v.to_ne_bytes());
            i += 8;
        }
        while i < n {
            // SAFETY: 범위 안.
            out[i] = unsafe { core::ptr::read_volatile(self.host.add(off + i)) };
            i += 1;
        }
    }
    /// `off`부터 바이트를 써 넣는다.
    pub fn write_bytes(&self, off: usize, data: &[u8]) {
        self.check(off, data.len());
        for (i, &b) in data.iter().enumerate() {
            // SAFETY: 범위 안.
            unsafe { core::ptr::write_volatile(self.host.add(off + i), b) };
        }
    }
    /// CPU 캐시에 있는 이 버퍼 내용을 메모리로 밀어 낸다(`clflush`). 장치가 캐시를 보지 않고(no-snoop) 읽는 버퍼용(xHCI 스크래치패드 등).
    pub fn flush_cache(&self) {
        #[cfg(target_arch = "x86_64")]
        {
            let mut o = 0;
            while o < self.len {
                // SAFETY: 이 버퍼 범위 안의 주소.
                unsafe { core::arch::x86_64::_mm_clflush(self.host.add(o)) };
                o += 64;
            }
            // SAFETY: 순서 울타리.
            unsafe { core::arch::x86_64::_mm_mfence() };
        }
    }
    /// 전부 0.
    pub fn zero(&self) {
        for i in 0..self.len / 8 {
            // SAFETY: 범위 안(4 KiB 단위라 8로 나누어떨어짐).
            unsafe { core::ptr::write_volatile((self.host as *mut u64).add(i), 0) };
        }
    }
    /// 돌려준다(Unmap + FreeBuffer). 장치가 더 이상 이 버퍼를 쓰지 않을 때(컨트롤러를 멈춘 뒤)만.
    pub fn free(self, _t: &BspToken) {
        // SAFETY: 이 버퍼를 잡은 PciIo 로 되돌린다.
        unsafe {
            ((*self.io).unmap)(self.io, self.mapping);
            ((*self.io).free_buffer)(self.io, self.pages, self.host as *mut c_void);
        }
    }
}

impl PciDev {
    /// BAR0 의 물리 주소(64비트 BAR 면 위 32비트까지). 메모리 BAR 가 아니면 `None`.
    pub fn bar0_address(&self, t: &BspToken) -> Option<u64> {
        let lo = self.cfg_read32(t, 0x10)?;
        if lo & 1 != 0 {
            return None; // I/O 공간
        }
        let hi = if (lo >> 1) & 3 == 2 { self.cfg_read32(t, 0x14)? } else { 0 };
        Some((u64::from(hi) << 32) | u64::from(lo & !0xf))
    }

    /// 넘겨받기 준비 1: 이 컨트롤러에서 **펌웨어 드라이버를 뗀다**(그 밑의 USB 장치들도 펌웨어에서 사라짐).
    /// 되돌리려면 [`PciDev::give_back`].
    pub fn take_over_prepare(&self, t: &BspToken) -> Status {
        // SAFETY: DisconnectController 함수 모양은 규격대로. 드라이버·자식 null = 이 컨트롤러의 모든 드라이버.
        let f: extern "efiapi" fn(Handle, Handle, Handle) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_DISCONNECT_CONTROLLER)) };
        f(self.handle, core::ptr::null_mut(), core::ptr::null_mut())
    }

    /// 넘겨받기 준비 1(랜카드용): 펌웨어 드라이버(SNP 등)를 떼되, 붙은 드라이버가 처음부터 없었던 것(`EFI_NOT_FOUND`)도 성공으로 본다.
    /// 랜카드는 펌웨어가 네트워크를 안 쓰면 드라이버가 안 붙어 있는 일이 흔하다(USB 컨트롤러는 항상 붙어 있음).
    pub fn take_over_nic(&self, t: &BspToken) -> Status {
        let s = self.take_over_prepare(t);
        if s == STATUS_NOT_FOUND { SUCCESS } else { s }
    }

    /// 넘겨받기 준비 2: 메모리 공간·버스 마스터(DMA)를 켠다(펌웨어 드라이버가 떨어지며 꺼 둘 수 있음).
    pub fn enable_bus_master(&self, _t: &BspToken) -> Status {
        // SAFETY: 펌웨어가 준 PciIo.
        unsafe { ((*self.io).attributes)(self.io, ATTR_OP_ENABLE, ATTR_MEMORY | ATTR_BUS_MASTER, core::ptr::null_mut()) }
    }

    /// DMA 버퍼 `pages`쪽(4 KiB 단위)을 잡고 장치 주소를 받는다. 0 으로 채워서 준다.
    pub fn dma_alloc(&self, _t: &BspToken, pages: usize) -> Option<DmaBuf> {
        let mut host: *mut c_void = core::ptr::null_mut();
        // SAFETY: AllocateBuffer: 종류 0(AllocateAnyPages), 메모리 4(EfiBootServicesData), 속성 0(4 GiB 아래).
        let s = unsafe { ((*self.io).allocate_buffer)(self.io, 0, 4, pages, &mut host, 0) };
        if s != SUCCESS || host.is_null() {
            return None;
        }
        let mut bytes = pages * 4096;
        let (mut dev, mut mapping) = (0u64, core::ptr::null_mut());
        // SAFETY: 방금 잡은 버퍼를 같이 쓰는 버퍼로 Map.
        let s = unsafe { ((*self.io).map)(self.io, MAP_COMMON_BUFFER, host, &mut bytes, &mut dev, &mut mapping) };
        if s != SUCCESS || bytes != pages * 4096 {
            // SAFETY: 위에서 잡은 것을 돌려줌.
            unsafe { ((*self.io).free_buffer)(self.io, pages, host) };
            return None;
        }
        let b = DmaBuf { io: self.io, host: host as *mut u8, dev, len: pages * 4096, pages, mapping };
        b.zero();
        Some(b)
    }

    /// UEFI 규격 방식의 DMA 영역: `AllocateBuffer`(4 GiB 아래, 4 KiB 정렬, 0 으로 채움)로 `pages` 쪽을 잡고 같은 장치에 `Map` 한다.
    /// 돌려주는 값 = (물리 주소, 장치가 보는 주소). 매핑은 돌려주지 않는다(프로그램 끝까지 씀 — 컨트롤러를 멈춘 뒤 프로그램이 끝나므로 Unmap 생략).
    /// 실패하면 펌웨어 상태 코드(`Map` 이 일부만 허락했으면 `Err(SHORT)`).
    pub fn alloc_common(&self, _t: &BspToken, pages: usize) -> Result<(usize, u64), Status> {
        let mut host: *mut c_void = core::ptr::null_mut();
        // SAFETY: AllocateBuffer: 종류는 무시됨(규격), 메모리 4(EfiBootServicesData), 속성 0(4 GiB 아래).
        let s = unsafe { ((*self.io).allocate_buffer)(self.io, 0, 4, pages, &mut host, 0) };
        if s != SUCCESS || host.is_null() {
            return Err(if s == SUCCESS { 0x8000_0000_0000_0009 } else { s });
        }
        let mut bytes = pages * 4096;
        let (mut dev, mut mapping) = (0u64, core::ptr::null_mut());
        // SAFETY: 방금 잡은 버퍼를 같이 쓰는 버퍼로 Map.
        let s = unsafe { ((*self.io).map)(self.io, MAP_COMMON_BUFFER, host, &mut bytes, &mut dev, &mut mapping) };
        if s != SUCCESS || bytes != pages * 4096 {
            // SAFETY: 위에서 잡은 것을 돌려줌.
            unsafe {
                if s == SUCCESS {
                    ((*self.io).unmap)(self.io, mapping);
                }
                ((*self.io).free_buffer)(self.io, pages, host);
            }
            return Err(if s == SUCCESS { ALLOC_COMMON_SHORT } else { s });
        }
        // SAFETY: 우리가 방금 잡은 pages×4 KiB (0 으로 채워 준다 — AllocateBuffer 는 0 을 보장하지 않음).
        unsafe { core::ptr::write_bytes(host as *mut u8, 0, bytes) };
        Ok((host as usize, dev))
    }

    /// 이미 잡아 둔 메모리(`host`, `bytes` 바이트)를 이 장치가 DMA 로 쓸 수 있게 허락받는다 (`Map(BusMasterCommonBuffer)`,
    /// 9.0.23 `vtd_hda_map`). 돌려주는 값 = (장치가 보는 주소, 허락된 바이트 수). 매핑은 돌려주지 않는다(프로그램 끝까지 씀).
    pub fn map_existing(&self, _t: &BspToken, host: usize, bytes: usize) -> Result<(u64, usize), Status> {
        let mut n = bytes;
        let (mut dev, mut mapping) = (0u64, core::ptr::null_mut());
        // SAFETY: 펌웨어가 준 PciIo. 호스트 주소는 우리가 4 GiB 아래에 잡은 DMA 영역.
        let s = unsafe { ((*self.io).map)(self.io, MAP_COMMON_BUFFER, host as *mut c_void, &mut n, &mut dev, &mut mapping) };
        if s == SUCCESS { Ok((dev, n)) } else { Err(s) }
    }

    /// 되돌리기: 펌웨어 드라이버를 다시 붙인다(컨트롤러는 미리 멈추고 리셋해 둘 것). 펌웨어가 USB 장치를 다시 찾는다.
    pub fn give_back(&self, t: &BspToken) -> Status {
        // SAFETY: ConnectController 함수 모양은 규격대로. 재귀 1 = 밑의 장치들까지.
        let f: extern "efiapi" fn(Handle, *const Handle, *const c_void, u8) -> Status = unsafe { core::mem::transmute(bs_fn(t, BS_CONNECT_CONTROLLER)) };
        f(self.handle, core::ptr::null(), core::ptr::null(), 1)
    }
}

// ---------------------------------------------------------------- 펌웨어 USB 장치
#[repr(C)]
struct UsbIo {
    control_transfer: extern "efiapi" fn(this: *mut UsbIo, req: *const [u8; 8], dir: u32, timeout_ms: u32, data: *mut c_void, len: usize, status: *mut u32) -> Status,
    bulk_transfer: *const c_void,
    async_interrupt_transfer: *const c_void,
    sync_interrupt_transfer: *const c_void,
    isochronous_transfer: *const c_void,
    async_isochronous_transfer: *const c_void,
    get_device_descriptor: extern "efiapi" fn(this: *mut UsbIo, desc: *mut [u8; 18]) -> Status,
    get_config_descriptor: *const c_void,
    get_interface_descriptor: extern "efiapi" fn(this: *mut UsbIo, desc: *mut [u8; 9]) -> Status,
}

/// 펌웨어가 다루는 USB 인터페이스 하나(장치 하나에 여러 개일 수 있음).
#[derive(Clone, Copy)]
pub struct UsbIface {
    pub handle: Handle,
    pub vendor: u16,
    pub product: u16,
    /// 인터페이스 분류: 0x03 HID(키보드·마우스), 0x08 대용량 저장, 0x09 허브, 0x01 오디오, 0x02/0x0A 통신(랜) …
    pub class: u8,
    pub subclass: u8,
    pub protocol: u8,
}

/// 펌웨어 USB 장치에 제어 요청 `req` 를 보내 답을 `buf` 에 받는다 (장치 → PC 방향만). 요청 길이(6~7 번째 바이트)는 `buf` 를 넘지 않아야 한다.
pub fn usb_control_in(t: &BspToken, h: Handle, req: &[u8; 8], buf: &mut [u8]) -> bool {
    let io = handle_protocol(t, h, &USB_IO_GUID) as *mut UsbIo;
    if io.is_null() || req[0] & 0x80 == 0 || usize::from(u16::from_le_bytes([req[6], req[7]])) > buf.len() {
        return false;
    }
    let mut st = 0u32;
    // SAFETY: 펌웨어가 준 UsbIo. 방향 0 = 받기, 받는 길이는 위에서 buf 안으로 확인했다.
    let s = unsafe { ((*io).control_transfer)(io, req, 0, 500, buf.as_mut_ptr().cast(), usize::from(u16::from_le_bytes([req[6], req[7]])), &mut st) };
    s == SUCCESS
}

/// 펌웨어 USB 인터페이스를 모두 찾는다.
pub fn usb_interfaces(t: &BspToken, out: &mut [Option<UsbIface>]) -> usize {
    let mut hs = [core::ptr::null_mut(); 128];
    let n = handles_with(t, &USB_IO_GUID, &mut hs);
    let mut k = 0;
    for &h in &hs[..n] {
        if k >= out.len() {
            break;
        }
        let io = handle_protocol(t, h, &USB_IO_GUID) as *mut UsbIo;
        if io.is_null() {
            continue;
        }
        let (mut d, mut i) = ([0u8; 18], [0u8; 9]);
        // SAFETY: 펌웨어가 준 UsbIo, 이미 읽어 둔 서술자를 복사해 줄 뿐(장치와 통신하지 않음).
        let ok = unsafe { ((*io).get_device_descriptor)(io, &mut d) == SUCCESS && ((*io).get_interface_descriptor)(io, &mut i) == SUCCESS };
        if !ok {
            continue;
        }
        out[k] = Some(UsbIface {
            handle: h,
            vendor: u16::from_le_bytes([d[8], d[9]]),
            product: u16::from_le_bytes([d[10], d[11]]),
            class: i[5],
            subclass: i[6],
            protocol: i[7],
        });
        k += 1;
    }
    k
}


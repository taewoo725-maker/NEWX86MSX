// made in Kim.T.W. 수정일 : 2026-11-28
//! virtio-snd 의 UEFI 붙임 — PCI 열거(`EFI_PCI_IO`)에서 1AF4:1059 를 찾아 모던 기능 목록의 영역 주소를 얻고,
//! 메모리 공간·버스 마스터를 켜고 인터럽트를 끈 뒤(폴링), DMA 메모리(`AllocateBuffer`+`Map` — IOMMU 가 켜져도 맞는 장치 주소)와
//! 링(보통 메모리 32 KiB)을 잡아 [`VirtioSnd`] 를 켠다. 실패하면 잡은 것을 풀고 펌웨어에 돌려준다.
//!
//! 펌웨어에는 보통 virtio-snd 드라이버가 없어 `DisconnectController` 가 `NOT_FOUND` 로 답한다(그래도 넘겨받은 것으로 본다).
//! 시작은 메인 코어에서(펌웨어 호출), 그 뒤 `service`·`raw_pos` 등은 MMIO·메모리만 쓴다.

use crate::BspToken;
use crate::mmio::Mmio;
use crate::uefi::bus::{DmaBuf, PciDev, STATUS_NOT_FOUND};
use crate::uefi::{SUCCESS, Status};
use crate::virtio_snd::{self, Dma, InitError, MEM_PAGES, PCI_DEVICE, PCI_VENDOR, RING_FRAMES, Regs, VirtioSnd};

/// 장치 레지스터(BAR 의 MMIO) + TSC 로 센 지연·시계
pub struct MmioRegs {
    m: Mmio,
    ticks_per_us: u64,
}

impl MmioRegs {
    /// # Safety
    /// `addr` 는 이 장치의 메모리 BAR 물리 주소 + 기능 목록이 알려 준 영역 오프셋이어야 한다(UEFI 는 그대로 매핑). 이후 접근은 그 영역 안.
    unsafe fn new(addr: u64, ticks_per_us: u64) -> Self {
        // SAFETY: 부른 쪽의 약속.
        Self { m: unsafe { Mmio::new(addr) }, ticks_per_us: ticks_per_us.max(1) }
    }
}

impl Regs for MmioRegs {
    fn r8(&self, off: usize) -> u8 {
        self.m.read8(off)
    }
    fn r16(&self, off: usize) -> u16 {
        self.m.read16(off)
    }
    fn r32(&self, off: usize) -> u32 {
        self.m.read32(off)
    }
    fn w8(&self, off: usize, v: u8) {
        self.m.write8(off, v);
    }
    fn w16(&self, off: usize, v: u16) {
        self.m.write16(off, v);
    }
    fn w32(&self, off: usize, v: u32) {
        self.m.write32(off, v);
    }
    fn delay_us(&self, us: u32) {
        let end = crate::time::tsc() + u64::from(us) * self.ticks_per_us;
        while crate::time::tsc() < end {
            core::hint::spin_loop();
        }
    }
    fn now_us(&self) -> u64 {
        crate::time::tsc() / self.ticks_per_us
    }
}

impl Dma for DmaBuf {
    fn dev_base(&self) -> u64 {
        self.dev
    }
    fn size(&self) -> usize {
        self.len()
    }
    fn r32(&self, off: usize) -> u32 {
        self.read32(off)
    }
    fn w32(&self, off: usize, v: u32) {
        self.write32(off, v);
    }
    fn read(&self, off: usize, out: &mut [u8]) {
        self.read_bytes(off, out);
    }
    fn write(&self, off: usize, data: &[u8]) {
        self.write_bytes(off, data);
    }
}

/// 켜진 virtio-snd 드라이버(UEFI)
pub type Driver = VirtioSnd<MmioRegs, DmaBuf, &'static mut [i16]>;

/// 시작 실패 이유(실패해도 장치는 펌웨어에 돌려준 뒤다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// 모던 기능 목록(공통·알림·장치 설정)이 없거나 모자람, 또는 BAR 가 메모리가 아님
    NoCaps,
    /// 펌웨어 드라이버를 못 뗐다
    TakeOver(Status),
    /// DMA 메모리를 못 잡았다
    NoDma,
    /// 링 메모리를 못 잡았다
    NoRing,
    /// 장치 초기화 실패
    Init(InitError),
}

/// 열거 결과에서 virtio-snd(1AF4:1059)를 찾는다(첫 번째).
pub fn find(pcis: &[Option<PciDev>]) -> Option<PciDev> {
    pcis.iter().flatten().find(|p| p.vendor == PCI_VENDOR && p.device == PCI_DEVICE).copied()
}

/// 영역 주소(BAR 기준 + 영역 안 오프셋)와 알림 배수
struct Addrs {
    common: u64,
    notify: u64,
    dev: u64,
    mult: u32,
}

fn addrs(t: &BspToken, pci: &PciDev) -> Option<Addrs> {
    let caps = virtio_snd::parse_caps(|o| pci.cfg_read32(t, o));
    if !caps.usable() {
        return None;
    }
    let at = |r: virtio_snd::Region| {
        let b = pci.bar(t, r.bar)?;
        (!b.io).then_some(b.addr + u64::from(r.off))
    };
    let (nr, mult) = caps.notify?;
    Some(Addrs { common: at(caps.common?)?, notify: at(nr)?, dev: at(caps.device?)?, mult })
}

/// 링 32 KiB (보통 메모리, 0 으로 채움). 돌려주지 않는다(프로그램 끝까지).
fn alloc_ring(t: &BspToken) -> Option<&'static mut [i16]> {
    let b = crate::uefi::alloc_pages(t, RING_FRAMES * 4, false)?;
    // SAFETY: AllocatePages 는 4 KiB 정렬(i16 정렬 충족), 길이 RING_FRAMES×4 바이트, 0 으로 채워짐(i16 로 유효), 이 손잡이만 씀.
    Some(unsafe { core::slice::from_raw_parts_mut(b.as_mut_ptr().cast::<i16>(), RING_FRAMES * 2) })
}

/// 장치를 넘겨받아 켜고 스트림을 시작한다. 실패하면 펌웨어에 돌려준다. 메인 코어에서만.
pub fn start(t: &BspToken, pci: PciDev, ticks_per_us: u64) -> Result<Driver, StartError> {
    let Some(a) = addrs(t, &pci) else {
        virtio_snd::note_unsupported("no usable modern virtio-pci capabilities");
        return Err(StartError::NoCaps);
    };
    let s = pci.take_over_prepare(t);
    if s != SUCCESS && s != STATUS_NOT_FOUND {
        return Err(StartError::TakeOver(s));
    }
    let _ = pci.enable_bus_master(t);
    pci.disable_interrupts(t);
    let Some(ring) = alloc_ring(t) else {
        let _ = pci.give_back(t);
        return Err(StartError::NoRing);
    };
    let Some(buf) = pci.dma_alloc(t, MEM_PAGES) else {
        let _ = pci.give_back(t);
        return Err(StartError::NoDma);
    };
    // SAFETY: 주소들은 이 장치의 메모리 BAR 물리 주소(설정 공간에서 방금 읽음, 메모리 공간은 위에서 켬)에 기능 목록 오프셋을 더한 것.
    let (c, n, d) = unsafe { (MmioRegs::new(a.common, ticks_per_us), MmioRegs::new(a.notify, ticks_per_us), MmioRegs::new(a.dev, ticks_per_us)) };
    match VirtioSnd::init(c, n, d, a.mult, buf, ring) {
        Ok(drv) => Ok(drv),
        Err(f) => {
            f.mem.free(t);
            let _ = pci.give_back(t);
            Err(StartError::Init(f.err))
        }
    }
}

/// 정상 끝내기: 멈춤·RELEASE·리셋 뒤 DMA 메모리를 돌려주고 펌웨어에 장치를 돌려준다(링 메모리는 남김).
pub fn finish(mut drv: Driver, t: &BspToken, pci: &PciDev) -> Status {
    drv.shutdown();
    let (_regs, mem, _ring) = drv.into_parts();
    mem.free(t);
    pci.give_back(t)
}

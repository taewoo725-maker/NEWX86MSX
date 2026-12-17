// made in Kim.T.W. 수정일 : 2026-11-28
//! UEFI 붙임 — PCI 랜카드를 펌웨어에서 넘겨받아 [`crate::rtl::Rtl`](Realtek)·[`crate::e1000::E1000`](Intel)·[`crate::virtio::VirtioNet`](virtio) 중
//! 장치 번호에 맞는 드라이버를 돌리고, 끝나면 펌웨어에 돌려준다.
//!
//! 넘겨받기 순서 (USB 컨트롤러 넘겨받기와 같은 방식): PCI 열거로 대상 찾기 → BAR(메모리) 읽기 → 펌웨어 드라이버 떼기(`DisconnectController`,
//! SNP·MNP 등 네트워크 스택이 이 카드를 쓰고 있어도 같이 떨어짐, 붙은 것이 없으면 `NOT_FOUND` 도 성공) → 메모리 공간·버스 마스터 켜기 →
//! 인터럽트 끄기(INTx·MSI·MSI-X, 폴링이므로) → ASPM·CLKREQ 끄기 → DMA 메모리(`AllocateBuffer`+`Map` — IOMMU(VT-d)가 켜진 PC 에서도 맞는 장치 주소) →
//! 칩 초기화. **어느 단계에서 실패해도** 잡은 것을 풀고 `ConnectController` 로 펌웨어에 돌려준다(에뮬은 계속).
//! 시작은 메인 코어에서(펌웨어 호출이 있음), 그 뒤 송수신은 IO 코어에서(`send`·`recv`·`link` 는 MMIO·메모리만).

use crate::chips::{DevId, Family};
use crate::desc;
use crate::e1000::E1000;
use crate::rtl::{Failed, InitError, Rtl};
use crate::virtio::{self, VirtioNet};
use crate::{Hw, Mem};
use hal::BspToken;
use hal::mmio::Mmio;
use hal::uefi::bus::{DmaBuf, PciDev};
use hal::uefi::{SUCCESS, Status};

/// 칩 레지스터(BAR 의 MMIO) + TSC 로 센 지연·시계
pub struct MmioHw {
    m: Mmio,
    ticks_per_us: u64,
}

impl MmioHw {
    /// # Safety
    /// `bar` 는 이 장치의 메모리 BAR 물리 주소여야 한다(UEFI 는 그대로 매핑). 이후 접근은 칩 레지스터 범위 안.
    unsafe fn new(bar: u64, ticks_per_us: u64) -> Self {
        // SAFETY: 부른 쪽의 약속.
        Self { m: unsafe { Mmio::new(bar) }, ticks_per_us: ticks_per_us.max(1) }
    }
}

impl Hw for MmioHw {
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
        let end = hal::time::tsc() + u64::from(us) * self.ticks_per_us;
        while hal::time::tsc() < end {
            core::hint::spin_loop();
        }
    }
    fn now_us(&self) -> u64 {
        hal::time::tsc() / self.ticks_per_us
    }
}

impl Mem for DmaBuf {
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

/// 시작 실패 이유(실패해도 카드는 펌웨어에 돌려준 뒤다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StartError {
    /// 메모리 BAR 가 없다(I/O 공간뿐이거나 주소 미할당)
    NoMemoryBar,
    /// 펌웨어 드라이버를 못 뗐다(상태 코드)
    TakeOver(Status),
    /// DMA 메모리를 못 잡았다
    NoDma,
    /// 칩 초기화 실패
    Init(InitError),
    /// virtio: 모던 기능 목록(공통·알림·장치 설정)이 없거나 모자람(레거시 I/O 전용 장치)
    NoCaps,
}

/// 열거 결과에서 우리가 구동할 PCI 랜카드를 찾는다(첫 번째). RTL8126 등 아직 구동 근거가 없는 것은 건너뛴다.
pub fn find(pcis: &[Option<PciDev>]) -> Option<(PciDev, &'static DevId)> {
    pcis.iter().flatten().filter(|p| p.is_network()).find_map(|p| {
        let id = crate::chips::lookup(p.vendor, p.device)?;
        (id.family != Family::Unsupported).then_some((*p, id))
    })
}

/// 열거 결과에서 알아보지만 구동하지 않는 카드(진단 줄용: RTL8126 등). 없으면 `None`.
pub fn find_unsupported(pcis: &[Option<PciDev>]) -> Option<&'static DevId> {
    pcis.iter().flatten().filter(|p| p.is_network()).find_map(|p| crate::chips::lookup(p.vendor, p.device).filter(|d| d.family == Family::Unsupported))
}

/// 구동하지 않는 PCI 랜카드(RTL8126 등)가 보이면 그 사실만 기록한다(시험판 진단). 아무것도 건드리지 않는다.
pub fn note_unsupported(pcis: &[Option<PciDev>]) {
    if let Some(id) = find_unsupported(pcis) {
        crate::diag_begin();
        dstage!("nic.pci");
        dnote!("nic {} present - not supported (no driver evidence yet), firmware keeps it", id.name);
    }
}

/// 장치 번호로 고른 드라이버
// 인스턴스는 하나뿐(IO 상태 안에 그대로 둔다 — 할당자 없음)이라 가장 큰 쪽에 맞춰도 낭비가 없다
#[allow(clippy::large_enum_variant)]
enum Drv {
    Rtl(Rtl<MmioHw, DmaBuf>),
    Virtio(VirtioNet<MmioHw, DmaBuf>),
    Intel(E1000<MmioHw, DmaBuf>),
}

/// 드라이버 종류에 상관없이 같은 모양으로 부른다
macro_rules! drv {
    (ref $self:expr, $d:ident => $e:expr) => {
        match &$self.drv {
            Drv::Rtl($d) => $e,
            Drv::Virtio($d) => $e,
            Drv::Intel($d) => $e,
        }
    };
    (mut $self:expr, $d:ident => $e:expr) => {
        match &mut $self.drv {
            Drv::Rtl($d) => $e,
            Drv::Virtio($d) => $e,
            Drv::Intel($d) => $e,
        }
    };
}

/// 넘겨받아 켠 PCI 랜카드.
pub struct PciNic {
    drv: Drv,
    pci: PciDev,
    label: &'static str,
}

/// virtio 모던 영역의 물리 주소(BAR 기준 주소 + 영역 안 오프셋)와 알림 배수
struct VirtioAddrs {
    common: u64,
    notify: u64,
    dev: u64,
    mult: u32,
}

/// virtio 기능 목록을 읽어 영역 주소로 바꾼다. 기능이 모자라거나 BAR 가 메모리가 아니면 `None`.
fn virtio_addrs(t: &BspToken, pci: &PciDev) -> Option<VirtioAddrs> {
    let caps = virtio::parse_caps(|o| pci.cfg_read32(t, o));
    dnote!("nic virtio caps common={:?} notify={:?} device={:?} isr={:?}", caps.common, caps.notify, caps.device, caps.isr);
    if !caps.usable() {
        return None;
    }
    let at = |r: virtio::Region| {
        let b = pci.bar(t, r.bar)?;
        (!b.io).then_some(b.addr + u64::from(r.off))
    };
    let (nr, mult) = caps.notify?;
    Some(VirtioAddrs { common: at(caps.common?)?, notify: at(nr)?, dev: at(caps.device?)?, mult })
}

/// 카드를 넘겨받아 칩을 켠다. 실패하면 펌웨어에 돌려주고 이유를 돌려준다. 메인 코어에서만 부를 것.
pub fn start(t: &BspToken, pci: PciDev, id: &'static DevId, ticks_per_us: u64) -> Result<PciNic, StartError> {
    crate::diag_begin();
    dstage!("nic.pci");
    let (sv, sd) = pci.subsystem(t);
    dnote!("nic pci {:04X}:{:04X} rev={:02X} sub={sv:04X}:{sd:04X} at {}:{}.{} {}", pci.vendor, pci.device, pci.revision(t), pci.bus, pci.dev, pci.func, id.name);
    // 메모리 BAR 찾기(64비트 BAR 는 둘째 칸을 건너뜀)
    let mut bar = None;
    let mut i = 0u8;
    while i < 6 {
        let b = pci.bar(t, i);
        if let Some(b) = b {
            dnote!("nic bar{i}={:X} io={} 64bit={}", b.addr, b.io, b.is64);
            if !b.io && bar.is_none() {
                bar = Some(b);
            }
        }
        i += if b.is_some_and(|b| b.is64) { 2 } else { 1 };
    }
    // virtio 는 BAR 하나가 아니라 기능 목록이 가리키는 영역들(여러 BAR 에 걸칠 수 있음)을 쓴다
    let vaddrs = if id.family == Family::Virtio {
        match virtio_addrs(t, &pci) {
            Some(a) => Some(a),
            None => {
                dnote!("nic virtio: no usable modern capabilities (legacy-only device?)");
                return Err(StartError::NoCaps);
            }
        }
    } else {
        None
    };
    let bar = match (bar, &vaddrs) {
        (Some(b), _) => b.addr,
        (None, Some(a)) => a.common,
        (None, None) => {
            dnote!("nic no memory BAR");
            return Err(StartError::NoMemoryBar);
        }
    };
    dstage!("nic.disc");
    let s = pci.take_over_nic(t);
    dnote!("nic DisconnectController status={s:#x}");
    if s != SUCCESS {
        return Err(StartError::TakeOver(s));
    }
    let _ = pci.enable_bus_master(t);
    pci.disable_interrupts(t);
    let aspm = pci.disable_aspm(t);
    dnote!("nic cmd={:04X} lnkctl-after={:?}", pci.cfg_read16(t, 4).unwrap_or(0), aspm);
    if id.family == Family::Rtl8125 {
        // OpenBSD rge: PCIe 확장 설정 0x70C 의 위쪽 바이트 조정 (확장 설정을 못 쓰는 플랫폼이면 무시됨)
        if let Some(v) = pci.cfg_read32(t, 0x70C) {
            let _ = pci.cfg_write32(t, 0x70C, (v & !0x3F00_0000) | 0x2700_0000);
        }
    }
    dstage!("nic.dma");
    let pages = if id.family == Family::Virtio { virtio::MEM_PAGES } else { desc::MEM_PAGES };
    let Some(buf) = pci.dma_alloc(t, pages) else {
        dnote!("nic dma_alloc failed pages={pages}");
        let s = pci.give_back(t);
        dnote!("nic give_back status={s:#x}");
        return Err(StartError::NoDma);
    };
    dnote!("nic dma dev={:X} pages={pages}", buf.dev);
    // SAFETY(아래 `MmioHw::new` 전부): 주소들은 이 장치의 메모리 BAR 물리 주소(방금 설정 공간에서 읽음, 펌웨어가 메모리 공간을 켜 줌 — 위에서 다시 켰다)에 기능 목록의 오프셋을 더한 것.
    let init: Result<Drv, (InitError, DmaBuf)> = match id.family {
        Family::Rtl8168 | Family::Rtl8125 => {
            let hw = unsafe { MmioHw::new(bar, ticks_per_us) };
            Rtl::init(hw, buf, id.family).map(Drv::Rtl).map_err(|Failed { err, mem, .. }| (err, mem))
        }
        Family::E1000 | Family::E1000e => {
            let hw = unsafe { MmioHw::new(bar, ticks_per_us) };
            E1000::init(hw, buf, id.family).map(Drv::Intel).map_err(|Failed { err, mem, .. }| (err, mem))
        }
        Family::Virtio => match &vaddrs {
            Some(a) => {
                let (c, n, d) = unsafe { (MmioHw::new(a.common, ticks_per_us), MmioHw::new(a.notify, ticks_per_us), MmioHw::new(a.dev, ticks_per_us)) };
                VirtioNet::init(c, n, d, a.mult, buf).map(Drv::Virtio).map_err(|Failed { err, mem, .. }| (err, mem))
            }
            None => Err((InitError::NoCaps, buf)),
        },
        Family::Unsupported => Err((InitError::Unsupported, buf)),
    };
    match init {
        Ok(drv) => {
            let nic = PciNic { drv, pci, label: id.name };
            dnote!("nic init ok {} mac={:02X?}", nic.rev_name(), nic.mac());
            Ok(nic)
        }
        Err((err, mem)) => {
            dnote!("nic init failed: {err:?}");
            mem.free(t);
            let s = pci.give_back(t);
            dnote!("nic give_back status={s:#x}");
            Err(StartError::Init(err))
        }
    }
}

impl PciNic {
    /// 칩 이름(상태 창용): "Realtek RTL8111/8168/8411"
    pub fn label(&self) -> &'static str {
        self.label
    }

    /// 칩 판 이름("RTL8168H/8111H" 등 — 기록용)
    pub fn rev_name(&self) -> &'static str {
        drv!(ref self, d => d.name())
    }

    pub fn mac(&self) -> [u8; 6] {
        drv!(ref self, d => d.mac())
    }

    /// 케이블 연결(칩에는 50 ms 마다만 묻는다)
    pub fn link(&mut self) -> bool {
        drv!(mut self, d => d.link())
    }

    /// 프레임 하나 보내기(이더넷 머리부터, FCS 제외)
    pub fn send(&mut self, frame: &[u8]) -> bool {
        drv!(mut self, d => d.tx(frame))
    }

    /// 받은 프레임 하나(길이, 0 = 없음)
    pub fn recv(&mut self, out: &mut [u8]) -> usize {
        drv!(mut self, d => d.rx(out))
    }

    /// 칩이 응답을 포기했나
    pub fn is_dead(&self) -> bool {
        drv!(ref self, d => d.is_dead())
    }

    /// 송수신 DMA 를 멈춘다(펌웨어에 돌려주기 전에, IO 코어가 끝날 때)
    pub fn stop(&mut self) {
        drv!(mut self, d => d.stop());
    }

    /// 돌려준다: 칩을 멈추고 DMA 메모리를 풀고 펌웨어 드라이버를 다시 붙인다(펌웨어가 카드를 다시 찾음). 상태 코드를 돌려준다.
    pub fn free(mut self, t: &BspToken) -> Status {
        self.stop();
        let mem = match self.drv {
            Drv::Rtl(d) => d.into_parts().1,
            Drv::Virtio(d) => d.into_parts().1,
            Drv::Intel(d) => d.into_parts().1,
        };
        mem.free(t);
        let s = self.pci.give_back(t);
        dnote!("nic free: ConnectController status={s:#x} (firmware driver re-attached)");
        s
    }
}

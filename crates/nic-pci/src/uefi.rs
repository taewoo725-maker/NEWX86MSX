// made in Kim.T.W. 수정일 : 2026-12-19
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
    /// 유선랜 블록(.DRV) — 아래 "유선랜 블록 길"
    Block(BlkDrv),
}

/// 드라이버 종류에 상관없이 같은 모양으로 부른다
macro_rules! drv {
    (ref $self:expr, $d:ident => $e:expr) => {
        match &$self.drv {
            Drv::Rtl($d) => $e,
            Drv::Virtio($d) => $e,
            Drv::Intel($d) => $e,
            Drv::Block($d) => $e,
        }
    };
    (mut $self:expr, $d:ident => $e:expr) => {
        match &mut $self.drv {
            Drv::Rtl($d) => $e,
            Drv::Virtio($d) => $e,
            Drv::Intel($d) => $e,
            Drv::Block($d) => $e,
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
            Drv::Block(mut d) => {
                d.stop();
                match d.into_mem() {
                    Some(m) => m,
                    None => {
                        let s = self.pci.give_back(t);
                        return s;
                    }
                }
            }
        };
        mem.free(t);
        let s = self.pci.give_back(t);
        dnote!("nic free: ConnectController status={s:#x} (firmware driver re-attached)");
        s
    }
}

// ---------------------------------------------------------------- 유선랜 블록(.DRV) 길 (2026-12-18)
//
// 순서 (설계방안 2장): 펌웨어 드라이버 떼기 → 버스 마스터 → 인터럽트·ASPM 끄기 → DMA 잡기 → 호스트 표 만들기 → `BlockNic::start`.
// 어느 단계든 실패하면 잡은 DMA 를 풀고 카드를 펌웨어에 돌려준 뒤 **같은 부팅에서 내장 드라이버**를 시작한다 (`start_with`).
// 블록을 부르는 것은 시작(메인 코어)과 그 뒤 송수신(IO 코어, 걸음마다 한 코어만)뿐이다.

use crate::block::{BlockErr, BlockNic};
use core::sync::atomic::{AtomicU64, Ordering};
use drvabi::lan::LanApi;
use drvabi::{Ctx, DrvFiles, HOST_MAGIC, HostApi};
use net::Nic;

/// 셸이 부팅 때 올려 둔 블록 하나 (이 칩을 맡는 것 — 고르기·지문 확인은 셸 몫)
#[derive(Clone, Copy)]
pub struct LanBlockInit {
    pub api: &'static LanApi,
    pub files: &'static DrvFiles,
    /// 블록 이름 (`RTL8168`) — 기록·장치 목록용
    pub name: &'static str,
    /// 파일 이름 (`RTL8168_v1.DRV`)
    pub file: &'static str,
    /// 열기·켜기 앞뒤에 부르는 지킴이 (`GUARD_BEGIN`·`GUARD_OK`·`GUARD_FAIL`): "시도 중" 표시를 걸고 빼고, 실패하면 이 PC 의 "안 되는 파일" 에 적는다
    pub guard: Option<fn(&BspToken, u8)>,
}

/// `LanBlockInit::guard` 단계: 열기·켜기 직전
pub const GUARD_BEGIN: u8 = 0;
/// 열기·켜기가 돌아왔고 칩이 켜졌다
pub const GUARD_OK: u8 = 1;
/// 열기·켜기가 돌아왔지만 실패했다
pub const GUARD_FAIL: u8 = 2;
/// 블록 열기·켜기에 주는 최대 시간 (초) — 넘으면 펌웨어가 PC 를 다시 시작하고, 다음 부팅은 이 블록을 건너뛴다 (무선랜과 같음)
pub const BLOCK_START_WATCHDOG_S: usize = 30;

/// 블록 길을 시도하다 실패한 까닭 (내장 드라이버로 넘어간 뒤 기록에 남긴다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockFail {
    /// 메모리 BAR 없음
    NoMemoryBar,
    /// 펌웨어 드라이버를 못 뗐다
    TakeOver(Status),
    /// DMA 를 못 잡았다
    NoDma,
    /// 블록이 시작을 못 했다 (표 머리·`open`·`start`)
    Block(BlockErr),
}

/// ms 시계(틱 → ms): `BlockNic` 이 `fn() -> u32` 만 받는다
static BLK_TPU: AtomicU64 = AtomicU64::new(1);
/// 블록 길로 켠 카드의 레지스터 한 번 읽는 시간 (µs, 올림 — 맨몸 PC 는 1, 가상 머신은 수십~수백). 지킴이의 한도 여유를 정한다
static BLK_READ_US: AtomicU64 = AtomicU64::new(0);

/// 블록 길로 켠 카드의 레지스터 읽기 한 번의 시간 (µs, 켜지 않았으면 0)
pub fn blk_read_us() -> u32 {
    BLK_READ_US.load(Ordering::Relaxed) as u32
}

fn blk_now_ms() -> u32 {
    (hal::time::tsc() / (BLK_TPU.load(Ordering::Relaxed).max(1) * 1000)) as u32
}

/// 블록의 호스트 쪽 몸 (움직이지 않는 메모리에 둔다 — 블록이 호스트 표 주소를 기억한다)
struct Bridge {
    host: HostApi,
    hw: MmioHw,
    mem: Option<DmaBuf>,
    pci: PciDev,
    /// 켜는 동안만 유효한 메인 코어 토큰 (켠 뒤 비움 — 펌웨어를 부르는 설정 공간 접근은 IO 코어에서 못 한다)
    t: *const BspToken,
}

fn br<'a>(c: Ctx) -> &'a mut Bridge {
    // SAFETY: ctx 는 `try_block` 이 넣은 움직이지 않는 `Bridge` 주소. 블록은 한 번에 한 코어(켜는 동안 메인, 그 뒤 IO)에서만 부른다.
    unsafe { &mut *c.cast::<Bridge>() }
}
extern "efiapi" fn h_r8(c: Ctx, o: u32) -> u8 {
    br(c).hw.r8(o as usize)
}
extern "efiapi" fn h_r16(c: Ctx, o: u32) -> u16 {
    br(c).hw.r16(o as usize)
}
extern "efiapi" fn h_r32(c: Ctx, o: u32) -> u32 {
    br(c).hw.r32(o as usize)
}
extern "efiapi" fn h_w8(c: Ctx, o: u32, v: u8) {
    br(c).hw.w8(o as usize, v)
}
extern "efiapi" fn h_w16(c: Ctx, o: u32, v: u16) {
    br(c).hw.w16(o as usize, v)
}
extern "efiapi" fn h_w32(c: Ctx, o: u32, v: u32) {
    br(c).hw.w32(o as usize, v)
}
extern "efiapi" fn h_dma_read(c: Ctx, off: usize, p: *mut u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 블록이 준 칸 (n 바이트)
    let out = unsafe { core::slice::from_raw_parts_mut(p, n) };
    match br(c).mem.as_ref().filter(|m| off.checked_add(n).is_some_and(|e| e <= m.size())) {
        Some(m) => m.read(off, out),
        None => out.fill(0), // 범위 밖은 패닉 대신 0
    }
}
extern "efiapi" fn h_dma_write(c: Ctx, off: usize, p: *const u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 블록이 준 바이트 (n 바이트)
    let data = unsafe { core::slice::from_raw_parts(p, n) };
    if let Some(m) = br(c).mem.as_ref().filter(|m| off.checked_add(n).is_some_and(|e| e <= m.size())) {
        m.write(off, data);
    }
}
extern "efiapi" fn h_dma_addr(c: Ctx, off: usize) -> u64 {
    br(c).mem.as_ref().map_or(0, |m| m.dev_base() + off as u64)
}
extern "efiapi" fn h_dma_size(c: Ctx) -> usize {
    br(c).mem.as_ref().map_or(0, |m| m.size())
}
extern "efiapi" fn h_ms(c: Ctx) -> u32 {
    (br(c).hw.now_us() / 1000) as u32
}
extern "efiapi" fn h_delay_us(c: Ctx, us: u32) {
    br(c).hw.delay_us(us)
}
extern "efiapi" fn h_fence(_c: Ctx) {
    core::sync::atomic::fence(Ordering::SeqCst);
}
extern "efiapi" fn h_log(_c: Ctx, p: *const u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 블록이 준 글 (n 바이트)
    let s = core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n.min(200)) }).unwrap_or("?");
    dnote!("nic blk: {s}");
    let _ = s;
}
extern "efiapi" fn h_cfg_read(c: Ctx, off: u32) -> u32 {
    let b = br(c);
    // SAFETY: `t` 는 켜는 함수가 잡은 메인 코어 토큰의 주소이고, 켠 뒤 비운다 (널이면 0).
    match unsafe { b.t.as_ref() } {
        Some(t) => b.pci.cfg_read32(t, off).unwrap_or(0),
        None => 0,
    }
}
extern "efiapi" fn h_cfg_write(c: Ctx, off: u32, v: u32) {
    let b = br(c);
    // SAFETY: 위와 같다.
    if let Some(t) = unsafe { b.t.as_ref() } {
        let _ = b.pci.cfg_write32(t, off, v);
    }
}
extern "efiapi" fn h_fatal(c: Ctx, p: *const u8, n: usize) {
    h_log(c, p, n); // 블록이 멈추기 직전의 말 (그 뒤 블록은 돌아오지 않는다)
}

/// 켜진 블록 하나 (`PciNic` 안에 든다)
pub struct BlkDrv {
    nic: BlockNic,
    bridge: *mut Bridge,
    name: &'static str,
}

impl BlkDrv {
    fn name(&self) -> &'static str {
        self.name
    }
    fn mac(&self) -> [u8; 6] {
        self.nic.mac()
    }
    fn link(&mut self) -> bool {
        self.nic.link()
    }
    fn tx(&mut self, f: &[u8]) -> bool {
        self.nic.tx(f)
    }
    fn rx(&mut self, out: &mut [u8]) -> usize {
        self.nic.rx(out)
    }
    fn is_dead(&self) -> bool {
        self.nic.is_dead()
    }
    fn stop(&mut self) {
        self.nic.stop();
    }
    /// 블록 통계 (기록·결과용)
    pub fn stats(&self) -> drvabi::lan::LanStats {
        self.nic.stats()
    }
    fn into_mem(self) -> Option<DmaBuf> {
        // SAFETY: `bridge` 는 `try_block` 이 둔 움직이지 않는 메모리. `stop` 은 이미 불렀다 — 이 뒤로 블록은 칩·DMA 를 만지지 않는다.
        unsafe { (*self.bridge).mem.take() }
    }
}

/// 블록으로 카드를 켠다 (메인 코어). 실패하면 DMA 를 풀고 카드를 펌웨어에 돌려 놓은 채 까닭을 돌려준다.
fn try_block(t: &BspToken, pci: PciDev, id: &'static DevId, ticks_per_us: u64, b: &LanBlockInit) -> Result<PciNic, BlockFail> {
    if !crate::block::header_ok(b.api) {
        return Err(BlockFail::Block(BlockErr::Header));
    }
    BLK_TPU.store(ticks_per_us.max(1), Ordering::Relaxed);
    // 메모리 BAR (처음 나오는 것 — 내장 `start` 와 같은 고르기, 64 비트 BAR 는 둘째 칸을 건너뜀)
    let mut bar = None;
    let mut i = 0u8;
    while i < 6 {
        let bb = pci.bar(t, i);
        if let Some(x) = bb
            && !x.io
            && bar.is_none()
        {
            bar = Some(x);
        }
        i += if bb.is_some_and(|x| x.is64) { 2 } else { 1 };
    }
    let Some(bar) = bar.map(|x| x.addr) else { return Err(BlockFail::NoMemoryBar) };
    dstage!("nic.blk");
    let s = pci.take_over_nic(t);
    dnote!("nic blk DisconnectController status={s:#x}");
    if s != SUCCESS {
        return Err(BlockFail::TakeOver(s));
    }
    let _ = pci.enable_bus_master(t);
    pci.disable_interrupts(t);
    let aspm = pci.disable_aspm(t);
    dnote!("nic blk cmd={:04X} lnkctl-after={:?}", pci.cfg_read16(t, 4).unwrap_or(0), aspm);
    let pages = (b.api.dma_bytes as usize).div_ceil(4096).max(1);
    let Some(buf) = pci.dma_alloc(t, pages) else {
        let s = pci.give_back(t);
        dnote!("nic blk dma_alloc failed pages={pages}; give_back status={s:#x}");
        return Err(BlockFail::NoDma);
    };
    // SAFETY: `bar` 는 이 장치의 메모리 BAR 물리 주소 (방금 설정 공간에서 읽음, 위에서 메모리 공간을 다시 켰다)
    let hw = unsafe { MmioHw::new(bar, ticks_per_us) };
    {
        // 레지스터 읽기 값싼가 재 본다 (0 번지 = 읽기만 해도 되는 칸): 가상 머신에서는 한 번이 수백 µs 가 될 수 있다
        let t0 = hal::time::tsc();
        for _ in 0..16 {
            let _ = hw.r32(0);
        }
        let us = hal::time::tsc().wrapping_sub(t0).div_ceil(16 * ticks_per_us.max(1));
        BLK_READ_US.store(us.min(100_000), Ordering::Relaxed);
        dnote!("nic blk mmio read ~{us} us");
    }
    let host = HostApi {
        magic: HOST_MAGIC,
        abi_version: drvabi::ABI_V1,
        size: core::mem::size_of::<HostApi>() as u32,
        _pad: 0,
        ctx: core::ptr::null_mut(),
        r8: h_r8,
        r16: h_r16,
        r32: h_r32,
        w8: h_w8,
        w16: h_w16,
        w32: h_w32,
        dma_read: h_dma_read,
        dma_write: h_dma_write,
        dma_addr: h_dma_addr,
        dma_size: h_dma_size,
        ms: h_ms,
        delay_us: h_delay_us,
        fence: h_fence,
        log: h_log,
        cfg_read: h_cfg_read,
        cfg_write: h_cfg_write,
        fatal: h_fatal,
        reserved: [0; 16],
    };
    let give_up = |buf: DmaBuf| {
        buf.free(t);
        let s = pci.give_back(t);
        dnote!("nic blk give_back status={s:#x}");
    };
    let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<Bridge>(), false) else {
        give_up(buf);
        return Err(BlockFail::NoDma);
    };
    let Ok(bridge) = hal::place::place(mem, Bridge { host, hw, mem: Some(buf), pci, t: core::ptr::from_ref(t) }) else {
        // 자리를 못 놓으면 DMA 를 풀 길이 없다 (버퍼는 값째 버려짐 — 일어나지 않는 길)
        let s = pci.give_back(t);
        dnote!("nic blk place failed; give_back status={s:#x}");
        return Err(BlockFail::NoDma);
    };
    bridge.host.ctx = core::ptr::from_mut(bridge).cast();
    let bp: *mut Bridge = bridge;
    // SAFETY: `bp` 는 방금 둔 움직이지 않는 메모리
    let host_p: *const HostApi = unsafe { core::ptr::addr_of!((*bp).host) };
    if let Some(g) = b.guard {
        g(t, GUARD_BEGIN);
    }
    hal::uefi::watchdog_arm(t, BLOCK_START_WATCHDOG_S);
    let started = BlockNic::start(b.api, host_p, b.files, blk_now_ms);
    hal::uefi::watchdog_off(t);
    if let Some(g) = b.guard {
        g(t, if started.is_ok() { GUARD_OK } else { GUARD_FAIL });
    }
    match started {
        Ok(nic) => {
            // SAFETY: 위와 같다 — 켠 뒤에는 펌웨어를 부르는 설정 공간 접근을 끊는다 (IO 코어는 BAR·DMA 만 쓴다)
            unsafe { (*bp).t = core::ptr::null() };
            dnote!("nic blk start ok {} file={} mac={:02X?}", b.name, b.file, nic.mac());
            Ok(PciNic { drv: Drv::Block(BlkDrv { nic, bridge: bp, name: b.name }), pci, label: id.name })
        }
        Err(e) => {
            dnote!("nic blk start failed: {e:?}");
            // `BlockNic::start` 가 실패하면 `stop` 까지 불렀다 — DMA 를 풀어도 칩이 건드리지 않는다
            // SAFETY: 위와 같다
            if let Some(m) = unsafe { (*bp).mem.take() } {
                give_up(m);
            } else {
                let _ = pci.give_back(t);
            }
            Err(BlockFail::Block(e))
        }
    }
}

/// 카드를 켠다: 블록(`blk`)이 있으면 먼저, 안 되면 **같은 부팅에서** 내장 드라이버. 돌려주는 것: 켠 결과, 블록이 실패했다면 그 까닭.
/// virtio 는 블록 길이 없다 (여러 BAR 가 필요 — 코어에 남김).
pub fn start_with(t: &BspToken, pci: PciDev, id: &'static DevId, ticks_per_us: u64, blk: Option<&LanBlockInit>) -> (Result<PciNic, StartError>, Option<BlockFail>) {
    let mut fail = None;
    if let Some(b) = blk
        && id.family != Family::Virtio
        && id.family != Family::Unsupported
    {
        match try_block(t, pci, id, ticks_per_us, b) {
            Ok(n) => return (Ok(n), None),
            Err(e) => fail = Some(e),
        }
    }
    (start(t, pci, id, ticks_per_us), fail)
}

impl PciNic {
    /// 블록으로 켜졌나
    pub fn is_block(&self) -> bool {
        matches!(self.drv, Drv::Block(_))
    }

    /// 블록 통계 (블록이 아니면 `None`)
    pub fn block_stats(&self) -> Option<drvabi::lan::LanStats> {
        match &self.drv {
            Drv::Block(b) => Some(b.stats()),
            _ => None,
        }
    }
}

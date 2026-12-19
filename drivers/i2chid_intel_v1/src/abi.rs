// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 함수 표([`drvabi::HostApi`])로 레지스터 길([`HostBus`])을 만들고, 터치 함수 표([`drvabi::touch::TouchApi`])를 내준다.
//!
//! - 호스트는 부팅 때 메인 코어에서 `open`·`probe` 를 부르고, 그 뒤 `step`·`handover`·`stat`·`power_off` 를 (한 번에 한 코어로, 겹치지 않게) 부른다.
//! - 드라이버 상태([`Tp`])는 이 파일 하나에 하나(정적 메모리, 할당자 없음).
//! - 시간: TSC 를 직접 읽는다 (`_rdtsc` — 호스트 표에 마이크로초 시계가 없어서). 호스트가 `TouchDesc::tpu` 로 틱/마이크로초를 알려 준다.

use core::cell::UnsafeCell;
use core::mem::MaybeUninit;
use core::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

use drvabi::touch::*;
use drvabi::{ABI_V1, DRV_MAGIC, DrvFiles, HOST_MAGIC, HostApi, PciId};

use crate::engine::Tp;
pub use crate::kind::{DRV_VERSION, NAME};

/// 맡는 PCI 장치 (없음 — 터치 블록은 BLOCK.INI 의 `Ids=ACPI:...` 로 맡는다). 표 자리만 이미지 안에 두는 한 칸
pub static IDS: [PciId; 1] = [PciId { vendor: 0, device: 0 }];

/// 호스트 함수로 만든 하드웨어 길
#[derive(Clone, Copy)]
pub struct HostBus {
    h: *const HostApi,
}

// SAFETY: 호스트 표는 프로그램 끝까지 살아 있고 안 바뀐다. 호스트 함수는 코어 어디서나 부를 수 있다(drvabi 약속).
unsafe impl Sync for HostBus {}

impl HostBus {
    /// `h` 는 [`host_ok`] 로 확인한 호스트 표여야 한다
    pub fn new(h: *const HostApi) -> Self {
        Self { h }
    }
    #[inline(always)]
    fn api(&self) -> &HostApi {
        // SAFETY: `new` 의 약속 — 호스트 표는 끝까지 살아 있고 확인을 마쳤다.
        unsafe { &*self.h }
    }
}

/// 호스트 표가 v1 이상인가 (표지·판·크기)
///
/// # Safety
/// `h` 는 널이거나 읽을 수 있는 호스트 표(앞 12 바이트 이상)여야 한다.
pub unsafe fn host_ok(h: *const HostApi) -> bool {
    if h.is_null() {
        return false;
    }
    // SAFETY: 널이 아닌 호스트 표 — 앞 세 칸(표지·판·크기)만 먼저 읽는다.
    let (m, v, s) = unsafe { ((*h).magic, (*h).abi_version, (*h).size) };
    m == HOST_MAGIC && v >= ABI_V1 && s as usize >= core::mem::size_of::<HostApi>()
}

impl TouchHw for HostBus {
    #[inline]
    fn r32(&self, off: u32) -> u32 {
        let h = self.api();
        (h.r32)(h.ctx, off)
    }
    #[inline]
    fn w32(&self, off: u32, v: u32) {
        let h = self.api();
        (h.w32)(h.ctx, off, v)
    }
    fn cfg_r(&self, off: u32) -> u32 {
        let h = self.api();
        (h.cfg_read)(h.ctx, off)
    }
    fn cfg_w(&self, off: u32, v: u32) {
        let h = self.api();
        (h.cfg_write)(h.ctx, off, v)
    }
    #[inline]
    fn tsc(&self) -> u64 {
        // SAFETY: RDTSC 는 x86_64 에서 늘 쓸 수 있다 (읽기만, 메모리를 안 만짐).
        unsafe { core::arch::x86_64::_rdtsc() }
    }
    fn delay_us(&self, us: u32) {
        let h = self.api();
        (h.delay_us)(h.ctx, us)
    }
    fn log(&self, s: &str) {
        let h = self.api();
        (h.log)(h.ctx, s.as_ptr(), s.len())
    }
}

// ---------------------------------------------------------------- 드라이버 하나 (정적 메모리)
struct Slot {
    d: UnsafeCell<MaybeUninit<Tp<HostBus>>>,
    live: AtomicBool,
}
// SAFETY: 호스트는 한 번에 한 코어에서만 부른다(부팅 때 메인 → 그 뒤 읽는 쪽 하나, 겹치지 않음 — drvabi 약속).
unsafe impl Sync for Slot {}

static SLOT: Slot = Slot { d: UnsafeCell::new(MaybeUninit::uninit()), live: AtomicBool::new(false) };
/// 패닉·`probe` 가 쓸 호스트 표
pub static HOST: AtomicPtr<HostApi> = AtomicPtr::new(core::ptr::null_mut());

fn drv() -> Option<&'static mut Tp<HostBus>> {
    if !SLOT.live.load(Ordering::Acquire) {
        return None;
    }
    // SAFETY: `live` 면 `probe` 가 값을 써 넣었다. 부르는 쪽은 한 번에 하나다(위 Sync 설명).
    Some(unsafe { (*SLOT.d.get()).assume_init_mut() })
}

fn drop_slot() {
    if SLOT.live.swap(false, Ordering::AcqRel) {
        // SAFETY: `live` 였으니 값이 있다.
        unsafe { (*SLOT.d.get()).assume_init_drop() };
    }
}

extern "efiapi" fn t_open(host: *const HostApi, _files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 주소 (drvabi 약속)
    if !unsafe { host_ok(host) } {
        return -1;
    }
    HOST.store(host as *mut HostApi, Ordering::Release);
    drop_slot();
    0
}

extern "efiapi" fn t_probe(d: *const TouchDesc, info: *mut TouchInfo) -> i32 {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `open` 이 확인해 둔 호스트 표 (없으면 널)
    if !unsafe { host_ok(h) } || d.is_null() || info.is_null() {
        return PROBE_NOT_OPEN;
    }
    drop_slot();
    // SAFETY: 호스트가 준 읽을 수 있는 칸들 (drvabi 약속)
    let (desc, inf) = unsafe { (*d, &mut *info) };
    match Tp::probe(HostBus::new(h), &desc, inf) {
        Ok(tp) => {
            // SAFETY: 빈 칸에 한 번 써 넣는다.
            unsafe { (*SLOT.d.get()).write(tp) };
            SLOT.live.store(true, Ordering::Release);
            PROBE_OK
        }
        Err(e) => e,
    }
}

extern "efiapi" fn t_step(budget_us: u32, out: *mut TouchMove) -> u32 {
    let (Some(tp), false) = (drv(), out.is_null()) else { return STEP_DEAD };
    // SAFETY: 호스트가 준 쓸 수 있는 칸
    tp.step(budget_us, unsafe { &mut *out })
}

extern "efiapi" fn t_handover(to_io: u32) {
    if let Some(tp) = drv() {
        tp.handover(to_io != 0);
    }
}

extern "efiapi" fn t_stat(out: *mut TouchStat) {
    if out.is_null() {
        return;
    }
    let s = drv().map(|tp| tp.stat_now()).unwrap_or_default();
    // SAFETY: 호스트가 준 쓸 수 있는 칸
    unsafe { *out = s };
}

extern "efiapi" fn t_power_off(abort: u32) {
    if let Some(tp) = drv() {
        tp.power_off(abort != 0);
    }
}

/// 연결부 표 담는 상자 (표 안에 가리킴이 있어 `Sync` 를 직접 약속)
pub struct Table(pub TouchApi);
// SAFETY: 표는 읽기만 하고 가리키는 곳(이름·장치 표)은 바뀌지 않는 정적 값이다.
unsafe impl Sync for Table {}

/// 터치 함수 표 v1
pub static TABLE: Table = Table(TouchApi {
    magic: DRV_MAGIC,
    abi_version: ABI_V1,
    size: core::mem::size_of::<TouchApi>() as u32,
    class: drvabi::CLASS_TOUCH,
    drv_version: DRV_VERSION,
    _pad: 0,
    name: NAME.as_ptr(),
    name_len: NAME.len(),
    ids: IDS.as_ptr(),
    ids_len: 0,
    bar: 0,
    dma_below_4g: 0,
    bar_uc_bytes: 0,
    dma_bytes: 0,
    open: t_open,
    probe: t_probe,
    step: t_step,
    handover: t_handover,
    stat: t_stat,
    power_off: t_power_off,
    reserved: [0; 16],
});

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    &TABLE.0 as *const TouchApi as usize
}

// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: 호스트 표([`HostApi`])의 포트 칸으로 [`Hw`] 를 만들고, 기종 블록 함수 표([`BoardApi`])를 내준다.
//! 본체는 부팅(고르기·무선 켜기)·끝내기·1 초 열 확인 때만 메인 코어에서 부른다 (겹쳐 부르지 않는다).
//! 이 파일도 블록마다 같은 내용으로 얼려 있다 (블록 고유 부분은 `blk.rs`).

use core::sync::atomic::{AtomicPtr, Ordering};

use drvabi::board::*;
use drvabi::{ABI_V1, DRV_MAGIC, DrvFiles, HOST_MAGIC, HostApi, PciId};

use crate::blk;
use crate::hw::Hw;

/// 호스트 표가 v1 이상인가 (표지·판·크기)
///
/// # Safety
/// `h` 는 널이거나 읽을 수 있는 호스트 표여야 한다.
pub unsafe fn host_ok(h: *const HostApi) -> bool {
    if h.is_null() {
        return false;
    }
    // SAFETY: 널이 아닌 호스트 표 — 앞 세 칸만 먼저 읽는다
    let (m, v, s) = unsafe { ((*h).magic, (*h).abi_version, (*h).size) };
    m == HOST_MAGIC && v >= ABI_V1 && s as usize >= core::mem::size_of::<HostApi>()
}

/// 호스트 표로 만든 손잡이. 포트 칸이 0 이면 그 일은 허락되지 않은 것 → 0 을 읽고 쓰기는 버린다.
pub struct HostHw {
    h: *const HostApi,
}

struct Line {
    b: [u8; 160],
    n: usize,
}

impl core::fmt::Write for Line {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
        Ok(())
    }
}

impl HostHw {
    fn api(&self) -> &HostApi {
        // SAFETY: `t_open` 이 `host_ok` 로 확인한 표 (프로그램 끝까지 산다 — drvabi 약속)
        unsafe { &*self.h }
    }
    fn slot(&self, i: usize) -> usize {
        self.api().reserved.get(i).copied().unwrap_or(0)
    }
}

impl Hw for HostHw {
    fn inb(&mut self, port: u16) -> u8 {
        match self.slot(SLOT_IN8) {
            0 => 0,
            // SAFETY: 호스트가 이 칸에 `PortIn8` 모양의 함수를 넣는다 (drvabi board 약속)
            f => unsafe { core::mem::transmute::<usize, PortIn8>(f)(self.api().ctx, port) },
        }
    }
    fn inw(&mut self, port: u16) -> u16 {
        match self.slot(SLOT_IN16) {
            0 => 0,
            // SAFETY: 위와 같음 (`PortIn16`)
            f => unsafe { core::mem::transmute::<usize, PortIn16>(f)(self.api().ctx, port) },
        }
    }
    fn outb(&mut self, port: u16, v: u8) {
        if let f @ 1.. = self.slot(SLOT_OUT8) {
            // SAFETY: 위와 같음 (`PortOut8`)
            unsafe { core::mem::transmute::<usize, PortOut8>(f)(self.api().ctx, port, v) }
        }
    }
    fn outw(&mut self, port: u16, v: u16) {
        if let f @ 1.. = self.slot(SLOT_OUT16) {
            // SAFETY: 위와 같음 (`PortOut16`)
            unsafe { core::mem::transmute::<usize, PortOut16>(f)(self.api().ctx, port, v) }
        }
    }
    fn ms(&mut self) -> u32 {
        let h = self.api();
        (h.ms)(h.ctx)
    }
    fn delay_us(&mut self, us: u32) {
        let h = self.api();
        (h.delay_us)(h.ctx, us)
    }
    fn log(&mut self, a: core::fmt::Arguments<'_>) {
        let mut l = Line { b: [0; 160], n: 0 };
        let _ = core::fmt::Write::write_fmt(&mut l, a);
        let h = self.api();
        (h.log)(h.ctx, l.b.as_ptr(), l.n);
    }
}

/// 패닉 때 알릴 호스트 표
pub static HOST: AtomicPtr<HostApi> = AtomicPtr::new(core::ptr::null_mut());

fn hw() -> Option<HostHw> {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `t_open` 이 확인해 넣은 표이거나 널
    unsafe { host_ok(h) }.then_some(HostHw { h })
}

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(t: &'static Table, magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    core::ptr::from_ref(&t.0) as usize
}

extern "efiapi" fn t_open(host: *const HostApi, _files: *const DrvFiles) -> i32 {
    // SAFETY: 본체가 준 표 주소 (drvabi 약속)
    if !unsafe { host_ok(host) } {
        return -1;
    }
    HOST.store(host.cast_mut(), Ordering::Release);
    0
}

extern "efiapi" fn t_probe(f: *const BoardFacts, plan: *mut BoardPlan) -> i32 {
    if f.is_null() || plan.is_null() {
        return -1;
    }
    // SAFETY: 널이 아닌 시험·본체 값. 크기를 확인한 뒤에만 전체를 읽는다
    let ok = unsafe { (*f).size as usize >= core::mem::size_of::<BoardFacts>() };
    if !ok {
        return -2;
    }
    // SAFETY: 위에서 크기 확인, 둘 다 본체가 준 칸 (겹치지 않음)
    let (f, plan) = unsafe { (&*f, &mut *plan) };
    match blk::probe(f) {
        Some(p) => {
            *plan = p;
            1
        }
        None => 0,
    }
}

extern "efiapi" fn t_power_off(info: *const OffInfo) -> i32 {
    if info.is_null() {
        return -1;
    }
    let Some(mut h) = hw() else { return -2 };
    // SAFETY: 널이 아닌 본체 값
    let info = unsafe { &*info };
    blk::power_off(&mut h, info)
}

extern "efiapi" fn t_thermal(t: *const ThermIn, out: *mut u32, budget_us: u32) -> i32 {
    if t.is_null() || out.is_null() {
        return -1;
    }
    // SAFETY: 널이 아닌 본체 값
    let (t, out) = unsafe { (&*t, &mut *out) };
    match blk::thermal(t, budget_us) {
        Some(n) => {
            *out = n;
            1
        }
        None => 0,
    }
}

extern "efiapi" fn t_wifi(op: u32) -> i32 {
    let Some(mut h) = hw() else { return -2 };
    blk::wifi_switch(&mut h, op)
}

/// 정적 표 감싸개 (`BoardApi` 는 포인터를 가져 그대로는 정적 값이 될 수 없다)
#[repr(transparent)]
pub struct Table(pub BoardApi);
// SAFETY: 표 안의 포인터는 이미지 안 상수(이름)를 가리키고 바뀌지 않는다
unsafe impl Sync for Table {}

/// 이 블록의 표
pub const fn table() -> Table {
    Table(BoardApi {
        magic: DRV_MAGIC,
        abi_version: ABI_V1,
        size: core::mem::size_of::<BoardApi>() as u32,
        class: drvabi::CLASS_BOARD,
        drv_version: blk::VERSION,
        _pad: 0,
        name: blk::NAME.as_ptr(),
        name_len: blk::NAME.len(),
        ids: NO_IDS.as_ptr(),
        ids_len: 0,
        bar: 0xFFFF_FFFF,
        dma_below_4g: 0,
        bar_uc_bytes: 0,
        dma_bytes: 0,
        open: t_open,
        probe: t_probe,
        power_off: t_power_off,
        thermal_poll: t_thermal,
        wifi_switch: t_wifi,
        fn_rsv: [0; 16],
        reserved: [0; 16],
    })
}

static NO_IDS: [PciId; 0] = [];

/// 패닉: 본체에 글을 남긴다 (그 뒤 이 드라이버는 멈춘다)
pub fn panic_note(info: &core::panic::PanicInfo<'_>) {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `t_open` 이 확인해 둔 호스트 표 (없으면 널)
    if unsafe { host_ok(h) } {
        let mut l = Line { b: [0; 160], n: 0 };
        let _ = core::fmt::Write::write_fmt(&mut l, format_args!("BOARD {} panic: {}", blk::NAME, info.message()));
        // SAFETY: `host_ok` 로 확인한 호스트 표
        let api = unsafe { &*h };
        (api.fatal)(api.ctx, l.b.as_ptr(), l.n);
    }
}

#[cfg(test)]
pub(crate) fn test_entry(t: &'static Table) -> usize {
    entry(t, drvabi::ENTRY_MAGIC, u64::from(drvabi::ABI_MAX))
}


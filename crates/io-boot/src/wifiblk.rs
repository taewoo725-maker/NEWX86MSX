// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선랜 드라이버 블록(.DRV)을 켜는 곳 — 셸이 부팅 때 고르고 올려 둔 블록([`BlockPlan`])을 `wifisvc::start` 가 먼저 켜 본다.
//!
//! - 호스트 함수 표(`drvabi::HostApi`)는 지금 붙박이 드라이버가 쓰는 [`PciBus`] 를 그대로 감싼다 (같은 MMIO·DMA·시계).
//! - 켜기 바로 앞에 "시도 중" 표시(UEFI 변수)를 쓰고, 돌아오면 지운다. 켜다 멈추면 다음 부팅에 그 파일을 건너뛴다.
//! - 켜기에 실패하면 "이 PC 에서 안 되는 파일" 목록(UEFI 변수)에 넣고, 같은 부팅에서 다음 후보 → 붙박이 드라이버 차례.
//! - 켠 뒤에는 지킴이(`drvmgr::wifi::Watch`)가 IO 코어 걸음마다 결론(됨·안 됨)을 내고, 셸이 그것을 `PCMEM.INI` 에 비동기로 적는다.
//!
//! 쓰는 일(UEFI 변수)은 모두 부팅 중 메인 코어에서만 한다.

use core::sync::atomic::{AtomicPtr, AtomicU32, Ordering};

use drvabi::{Ctx, DrvApi, DrvFiles, HOST_MAGIC, HostApi};
use drvmgr::marker::{self, Mark};
use drvmgr::wifi::{BlockDev, Verdict};
use hal::BspToken;
use wifi::ath10k::Bus;
use wifi::dev::LogSink;

use crate::wifisvc::PciBus;

/// 후보 하나 (셸이 올려 둔 것)
#[derive(Clone, Copy)]
pub struct BlockCand {
    pub api: &'static DrvApi,
    /// 파일 이름 (`RTL8822CE_v1.DRV`)
    pub file: &'static str,
    /// 장치 목록에 보일 이름 (`Realtek RTL8822CE (Wi-Fi) [RTL8822CE_v1]`)
    pub label: &'static str,
    pub sha: [u8; 32],
}

/// 셸이 정한 블록 계획 (부팅 동안 한 번)
pub struct BlockPlan {
    /// 이 블록이 맡는 칩 (vid, did)
    pub chip: (u16, u16),
    /// 첫째·대신 쓸 것
    pub cands: [Option<BlockCand>; 2],
    /// 자료 파일 (펌웨어 등, `Data=` 순서)
    pub files: DrvFiles,
}

static PLAN: AtomicPtr<BlockPlan> = AtomicPtr::new(core::ptr::null_mut());

/// 셸이 부르는 곳: 블록 계획을 건넨다 (`start_mode` 앞, 메인 코어)
pub fn set_wifi_block(p: &'static BlockPlan) {
    PLAN.store((p as *const BlockPlan).cast_mut(), Ordering::Release);
}

pub(crate) fn plan() -> Option<&'static BlockPlan> {
    // SAFETY: `set_wifi_block` 이 넣은 'static 값 (또는 널)
    unsafe { PLAN.load(Ordering::Acquire).as_ref() }
}

/// 결과: 하위 8 비트 = 쓰는 후보 번호+1 (0 = 블록 안 씀), 그 위 8 비트 = 지킴이 결론(0 아직 1 됨 2 칩실패 3 공유기못봄 4 IP못받음),
/// 16 비트 = 켜기 실패한 후보 표시(비트 0·1), 24 비트 = 셸이 가져갔음
static RESULT: AtomicU32 = AtomicU32::new(0);

pub(crate) fn set_used(i: usize) {
    RESULT.fetch_or((i as u32 + 1) & 0xFF, Ordering::Relaxed);
}
pub(crate) fn set_start_failed(i: usize) {
    RESULT.fetch_or(1 << (16 + i), Ordering::Relaxed);
}
pub(crate) fn set_verdict(v: Verdict) {
    let c = match v {
        Verdict::Good => 1,
        Verdict::DevFailed => 2,
        Verdict::NoAps => 3,
        Verdict::NoIp => 4,
    };
    RESULT.fetch_or(c << 8, Ordering::Release);
}

/// 셸이 묻는다: 블록 결과 (쓰는 후보, 지킴이 결론 — 한 번만 `Some`), 켜기 실패한 후보 표시.
pub fn wifi_block_result() -> (Option<usize>, Option<Verdict>, u8) {
    let r = RESULT.load(Ordering::Acquire);
    let used = (r & 0xFF).checked_sub(1).map(|i| i as usize);
    let v = match (r >> 8) & 0xFF {
        1 => Some(Verdict::Good),
        2 => Some(Verdict::DevFailed),
        3 => Some(Verdict::NoAps),
        4 => Some(Verdict::NoIp),
        _ => None,
    };
    let v = if v.is_some() && r & (1 << 24) == 0 {
        RESULT.fetch_or(1 << 24, Ordering::Relaxed);
        v
    } else {
        None
    };
    (used, v, ((r >> 16) & 3) as u8)
}

/// 셸이 묻는다 (기록을 건드리지 않음): 쓰는 후보 번호 (블록을 안 쓰면 `None`)
pub fn wifi_block_used() -> Option<usize> {
    (RESULT.load(Ordering::Acquire) & 0xFF).checked_sub(1).map(|i| i as usize)
}

/// 블록 하나의 몸 (켜진 무선 메모리 안에 그대로 — 주소가 안 바뀐다)
pub(crate) struct Blk {
    pub(crate) dev: BlockDev,
    pub(crate) bus: PciBus,
    host: HostApi,
    files: DrvFiles,
    pub(crate) label: &'static str,
}

impl Blk {
    pub(crate) fn new(c: &BlockCand, bus: PciBus, files: DrvFiles) -> Self {
        Self { dev: BlockDev::new(c.api, c.label), bus, host: host_api(), files, label: c.label }
    }

    /// 자리를 잡은 뒤(움직이지 않는 메모리) 호스트 표의 ctx 를 맞추고 드라이버에 건넨다. 0 = 됨
    pub(crate) fn open(&mut self) -> i32 {
        self.host.ctx = (&mut self.bus as *mut PciBus).cast();
        self.dev.open(&self.host, &self.files)
    }
}

// ---------------------------------------------------------------- 시도 표시 (메인 코어, 부팅 중)
pub(crate) fn mark_try(t: &BspToken, chip: (u16, u16), sha: &[u8; 32]) {
    let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &Mark::new(drvabi::CLASS_WIFI, chip, sha).bytes());
}
pub(crate) fn clear_try(t: &BspToken) {
    let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &[]);
}
/// 이 PC 의 "안 되는 파일" 목록에 더한다
pub(crate) fn mark_bad(t: &BspToken, chip: (u16, u16), sha: &[u8; 32]) {
    let mut cur = [0u8; marker::ENTRY * marker::MAX_BAD];
    let n = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut cur).unwrap_or(0);
    let mut out = [0u8; marker::ENTRY * marker::MAX_BAD];
    let m = marker::bad_add(&cur[..n], &Mark::new(drvabi::CLASS_WIFI, chip, sha), &mut out);
    let _ = hal::uefi::nv::var_set(t, marker::BAD_VAR, &out[..m]);
}

// ---------------------------------------------------------------- 호스트 함수 표 (ctx = PciBus)
fn bus<'a>(c: Ctx) -> &'a mut PciBus {
    // SAFETY: ctx 는 `Blk::open` 이 넣은, 움직이지 않는 `PciBus` 주소. 드라이버는 한 코어(켜는 동안 메인, 그 뒤 IO)에서만 부른다.
    unsafe { &mut *c.cast::<PciBus>() }
}
extern "efiapi" fn h_r8(c: Ctx, o: u32) -> u8 {
    wifi::rtw_io::Bus::r8(bus(c), o)
}
extern "efiapi" fn h_r16(c: Ctx, o: u32) -> u16 {
    wifi::rtw_io::Bus::r16(bus(c), o)
}
extern "efiapi" fn h_r32(c: Ctx, o: u32) -> u32 {
    wifi::rtw_io::Bus::r32(bus(c), o)
}
extern "efiapi" fn h_w8(c: Ctx, o: u32, v: u8) {
    wifi::rtw_io::Bus::w8(bus(c), o, v)
}
extern "efiapi" fn h_w16(c: Ctx, o: u32, v: u16) {
    wifi::rtw_io::Bus::w16(bus(c), o, v)
}
extern "efiapi" fn h_w32(c: Ctx, o: u32, v: u32) {
    wifi::rtw_io::Bus::w32(bus(c), o, v)
}
extern "efiapi" fn h_dma_read(c: Ctx, off: usize, p: *mut u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 드라이버가 준 칸 (n 바이트)
    Bus::dma_read(bus(c), off, unsafe { core::slice::from_raw_parts_mut(p, n) });
}
extern "efiapi" fn h_dma_write(c: Ctx, off: usize, p: *const u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 드라이버가 준 바이트 (n 바이트)
    Bus::dma_write(bus(c), off, unsafe { core::slice::from_raw_parts(p, n) });
}
extern "efiapi" fn h_dma_addr(c: Ctx, off: usize) -> u64 {
    u64::from(Bus::dma_addr(bus(c), off))
}
extern "efiapi" fn h_dma_size(c: Ctx) -> usize {
    Bus::dma_size(bus(c))
}
extern "efiapi" fn h_ms(c: Ctx) -> u32 {
    Bus::ms(bus(c))
}
extern "efiapi" fn h_delay_us(c: Ctx, us: u32) {
    Bus::delay_us(bus(c), us)
}
extern "efiapi" fn h_fence(c: Ctx) {
    Bus::fence(bus(c))
}
extern "efiapi" fn h_log(c: Ctx, p: *const u8, n: usize) {
    if p.is_null() {
        return;
    }
    // SAFETY: 드라이버가 준 글 (n 바이트)
    let s = core::str::from_utf8(unsafe { core::slice::from_raw_parts(p, n) }).unwrap_or("?");
    bus(c).line(format_args!("{s}"));
}
extern "efiapi" fn h_cfg_read(c: Ctx, off: u32) -> u32 {
    Bus::cfg_read(bus(c), off)
}
extern "efiapi" fn h_cfg_write(c: Ctx, off: u32, v: u32) {
    Bus::cfg_write(bus(c), off, v)
}
extern "efiapi" fn h_fatal(c: Ctx, p: *const u8, n: usize) {
    // 드라이버가 멈추기 직전에 남기는 말 (그 뒤 드라이버는 돌아오지 않는다)
    h_log(c, p, n);
}

fn host_api() -> HostApi {
    HostApi {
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
    }
}

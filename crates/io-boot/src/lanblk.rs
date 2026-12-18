// made in Kim.T.W. 수정일 : 2026-12-19
//! 유선랜 드라이버 블록(.DRV)의 계획과 결과 — 셸이 부팅 때 이 PC 의 PCI 랜카드를 맡는 블록을 골라 올려 두면([`set_lan_block`]),
//! 카드를 켜는 곳(`start_mode`, 메인 코어)이 먼저 블록으로 켜 보고 안 되면 같은 부팅에서 내장 드라이버로 켠다 (`nic_pci::uefi::start_with`).
//! 켠 뒤 IO 코어가 송수신 시간을 재어 지킴이(`drvmgr::lan::Watch`)에 알리고, 느리면 블록만 멈춘다 (IO 코어가 막히지 않게).
//!
//! 결과([`lan_block_result`])는 셸의 메인 고리가 기다리지 않고 읽어 `PCMEM.INI` 에 적는다.

use core::sync::atomic::{AtomicI32, AtomicPtr, AtomicU32, AtomicU64, Ordering};

use nic_pci::uefi::{BlockFail, LanBlockInit};

/// 셸이 정한 블록 계획 (부팅 동안 한 번)
pub struct LanPlan {
    /// 이 블록이 맡는 카드 (vid, did)
    pub chip: (u16, u16),
    /// 고른 파일의 sha256 ("시도 중"·"안 되는 파일" 표시의 열쇠)
    pub sha: [u8; 32],
    pub init: LanBlockInit,
}

/// 이 PC 에서 내장 드라이버가 구동할 수 있는 PCI 랜카드 (셸이 블록을 고를 때 쓴다). 없으면 `None`
pub fn lan_present(pcis: &[Option<hal::uefi::bus::PciDev>]) -> Option<hal::uefi::bus::PciDev> {
    nic_pci::uefi::find(pcis).map(|(d, _)| d)
}

static PLAN: AtomicPtr<LanPlan> = AtomicPtr::new(core::ptr::null_mut());

/// 셸이 부르는 곳: 블록 계획을 건넨다 (`start_mode` 앞, 메인 코어)
pub fn set_lan_block(p: &'static LanPlan) {
    PLAN.store((p as *const LanPlan).cast_mut(), Ordering::Release);
}

/// 이 카드(vid:did)를 맡는 블록
pub(crate) fn plan_for(vendor: u16, device: u16) -> Option<&'static LanBlockInit> {
    // SAFETY: `set_lan_block` 이 넣은 'static 값 (또는 널)
    unsafe { PLAN.load(Ordering::Acquire).as_ref() }.filter(|p| p.chip == (vendor, device)).map(|p| &p.init)
}

/// 시험판 기록 한 줄 (IO 코어·메인 어디서든, 기다리지 않음 — 일반판은 버림)
pub(crate) fn log(a: core::fmt::Arguments<'_>) {
    let _ = a;
}

/// 블록 열기·켜기 지킴이 (`nic_pci::uefi::LanBlockInit::guard` 로 건넨다 — 부팅 중 메인 코어):
/// 앞에서 "시도 중" 표시(UEFI 변수 `X86MsxDrvTry`)를 걸고, 돌아오면 빼며, 실패하면 이 PC 의 "안 되는 파일" 에 적는다.
/// 블록이 안에서 멈추면 표시가 남고(감시 타이머가 PC 를 다시 시작) 다음 부팅의 블록 고르기가 이 파일을 건너뛴다.
pub fn lan_try_guard(t: &hal::BspToken, phase: u8) {
    // SAFETY: `set_lan_block` 이 넣은 'static 값 (또는 널)
    let Some(p) = (unsafe { PLAN.load(Ordering::Acquire).as_ref() }) else { return };
    use drvmgr::marker::{self, Mark};
    let m = Mark::new(drvabi::CLASS_LAN, p.chip, &p.sha);
    match phase {
        nic_pci::uefi::GUARD_BEGIN => {
            let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &m.bytes());
            log(format_args!("DRVM.lan start file={} watchdog={}s", p.init.file, nic_pci::uefi::BLOCK_START_WATCHDOG_S));
        }
        _ => {
            let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &[]);
            if phase == nic_pci::uefi::GUARD_FAIL {
                let mut cur = [0u8; marker::ENTRY * marker::MAX_BAD];
                let n = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut cur).unwrap_or(0);
                let mut out = [0u8; marker::ENTRY * marker::MAX_BAD];
                let w = marker::bad_add(&cur[..n], &m, &mut out);
                let _ = hal::uefi::nv::var_set(t, marker::BAD_VAR, &out[..w]);
            }
        }
    }
}

// 결과 칸: 비트 0 = 블록이 켜졌다, 1 = 블록이 켜기에 실패(내장으로 넘어감), 2 = 지킴이가 멈췄다, 3 = IP 를 받았다, 4 = 셸이 가져간 결과 표시(IP)
static RESULT: AtomicU32 = AtomicU32::new(0);
static FAIL_KIND: AtomicU32 = AtomicU32::new(0);
static FAIL_CODE: AtomicI32 = AtomicI32::new(0);
/// TSC 초당 마이크로초 틱 (IO 코어의 시간 재기용)
static TPU: AtomicU64 = AtomicU64::new(1);

pub(crate) fn set_tpu(ticks_per_us: u64) {
    TPU.store(ticks_per_us.max(1), Ordering::Relaxed);
}
pub(crate) fn tpu() -> u64 {
    TPU.load(Ordering::Relaxed).max(1)
}

/// 켠 결과를 적는다 (메인 코어, 부팅)
pub(crate) fn note_start(had_block: bool, used: bool, fail: Option<BlockFail>) {
    if !had_block {
        return;
    }
    if used {
        RESULT.fetch_or(1, Ordering::Release);
    }
    if let Some(f) = fail {
        let (k, c) = match f {
            BlockFail::NoMemoryBar => (1, 0),
            BlockFail::TakeOver(s) => (2, s as i32),
            BlockFail::NoDma => (3, 0),
            BlockFail::Block(nic_pci::block::BlockErr::Header) => (4, 0),
            BlockFail::Block(nic_pci::block::BlockErr::Open(c)) => (5, c),
            BlockFail::Block(nic_pci::block::BlockErr::Start(c)) => (6, c),
        };
        FAIL_KIND.store(k, Ordering::Relaxed);
        FAIL_CODE.store(c, Ordering::Relaxed);
        RESULT.fetch_or(2, Ordering::Release);
    }
    if used {
        log(format_args!("DRVM.lan start res=ok (block drives the card)"));
    } else if fail.is_some() {
        let w = fail_word();
        log(format_args!("DRVM.lan start res=fail why={w} -> built-in driver takes the card in the same boot"));
    }
}

/// IO 코어: 지킴이가 블록을 멈췄다
pub(crate) fn note_tripped() {
    log(format_args!("DRVM.lan watch verdict=slow (block stopped, wired shows no link)"));
    RESULT.fetch_or(4, Ordering::Release);
}
/// IO 코어: 블록으로 켠 유선에서 IP 를 받았다
pub(crate) fn note_ip() {
    if RESULT.fetch_or(8, Ordering::Release) & 8 == 0 {
        log(format_args!("DRVM.lan link=up ip=ok via=block (verdict good)"));
    }
}

/// 켜기 실패 까닭 한 낱말
fn fail_word() -> &'static str {
    match FAIL_KIND.load(Ordering::Relaxed) {
        1 => "no_bar",
        2 => "take_over",
        3 => "no_dma",
        4 => "header",
        5 => "open",
        _ => drvmgr::lan::err_word(FAIL_CODE.load(Ordering::Relaxed)),
    }
}

/// 셸이 묻는 블록 결과
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LanResult {
    /// 블록으로 켜졌다
    pub used: bool,
    /// 블록이 켜기에 실패해 같은 부팅에서 내장 드라이버로 넘어갔다 (한 낱말 까닭)
    pub start_fail: Option<&'static str>,
    /// 켠 뒤 지킴이가 너무 느려 멈췄다
    pub slow: bool,
    /// IP 를 받았다 (한 번만 `true` — 셸이 가져가면 지움)
    pub ip: bool,
}

/// 셸 메인 고리가 기다리지 않고 읽는다. `ip` 는 처음 한 번만 `true`.
pub fn lan_block_result() -> LanResult {
    let r = RESULT.load(Ordering::Acquire);
    let start_fail = (r & 2 != 0).then(fail_word);
    let ip = r & 8 != 0 && r & 16 == 0;
    if ip {
        RESULT.fetch_or(16, Ordering::Relaxed);
    }
    LanResult { used: r & 1 != 0, start_fail, slow: r & 4 != 0, ip }
}


// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 [`UsbSoundHost`] 로 제어 전송을 보내고, [`UsbSoundApi`] 함수 표를 내준다.
//!
//! - 호스트는 부팅 열거(`plan`)와 소리 시작·끝·음 끄기(`start`·`stop`·`mute`)에서만 부른다. 소리가 나는 동안의 패킷 만들기는 절대 안 부른다.
//! - 블록 상태는 호스트 표 주소 하나뿐 (정적 메모리, 할당자 없음). 호스트가 제어 전송 횟수·시간을 매기고 허락한 요청만 보내 준다.

use core::sync::atomic::{AtomicPtr, Ordering};

use drvabi::usbsound::{CTL_BUDGET, CTL_DEV_BASE, CTL_FORBIDDEN, MAX_CFG, PLAN_FAILED, PLAN_NOT_MINE, PLAN_OK, USB_SOUND_FNS, UsbDevInfo, UsbSoundApi, UsbSoundHost, UsbSoundPlan, VARIANT_USB_AUDIO};
use drvabi::{ABI_V1, CLASS_SOUND, DRV_MAGIC, DrvFiles, HOST_MAGIC, PciId};

use crate::desc::Setup;
use crate::seq;
use crate::uac::Control;

/// 이 블록의 판 (`USBAUDIO_v1`)
pub const DRV_VERSION: u32 = 1;
/// 블록 이름 (이미지 안)
pub const NAME: &str = "USB Audio Class 1/2 playback setup";
/// 맡는 USB `vid:pid` (없음 — BLOCK.INI 의 `USBCLASS:01/02` 분류로 맡는다)
pub static IDS: [PciId; 0] = [];

/// `open` 이 받아 둔 호스트 표 (없으면 널)
pub static HOST: AtomicPtr<UsbSoundHost> = AtomicPtr::new(core::ptr::null_mut());

/// 호스트 표가 v1 이상인가 (표지·판·크기)
///
/// # Safety
/// `h` 는 널이거나 읽을 수 있는 호스트 표(앞 12 바이트 이상)여야 한다.
pub unsafe fn host_ok(h: *const UsbSoundHost) -> bool {
    if h.is_null() {
        return false;
    }
    // SAFETY: 널이 아닌 호스트 표 — 앞 세 칸(표지·판·크기)만 먼저 읽는다.
    let (m, v, s) = unsafe { ((*h).magic, (*h).abi_version, (*h).size) };
    m == HOST_MAGIC && v >= ABI_V1 && s as usize >= core::mem::size_of::<UsbSoundHost>()
}

fn host<'a>() -> Option<&'a UsbSoundHost> {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `t_open` 가 `host_ok` 로 확인해 둔 표 (호스트가 끝까지 산다)
    if unsafe { host_ok(h) } { Some(unsafe { &*h }) } else { None }
}

/// 호스트의 제어 전송 길을 `uac::Control` 로 (요청 8 바이트를 풀어 `ctl` 로)
struct HostCtl<'a>(&'a UsbSoundHost);

impl HostCtl<'_> {
    fn go(&mut self, s: Setup, buf: *mut u8, len: usize) -> Result<(), u8> {
        let (value, index) = (u16::from_le_bytes([s[2], s[3]]), u16::from_le_bytes([s[4], s[5]]));
        let r = (self.0.ctl)(self.0.ctx, s[0], s[1], value, index, buf, len as u16, drvabi::usbsound::CTL_TIMEOUT_MS);
        match r {
            n if n >= 0 => Ok(()),
            CTL_BUDGET => Err(0xFD),
            CTL_FORBIDDEN => Err(0xFC),
            n => Err((CTL_DEV_BASE - n) as u8),
        }
    }
}

impl Control for HostCtl<'_> {
    fn out(&mut self, setup: Setup, data: &[u8]) -> Result<(), u8> {
        // 호스트가 읽기만 하는 칸 (쓰기 방향이라 바꾸지 않는다) — 복사해서 준다
        let mut tmp = [0u8; 16];
        let n = data.len().min(tmp.len());
        tmp[..n].copy_from_slice(&data[..n]);
        self.go(setup, tmp.as_mut_ptr(), n)
    }
    fn inp(&mut self, setup: Setup, buf: &mut [u8]) -> Result<(), u8> {
        let n = buf.len();
        self.go(setup, buf.as_mut_ptr(), n)
    }
}

extern "efiapi" fn t_open(h: *const UsbSoundHost, _files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 — `host_ok` 가 앞 칸만 먼저 본다
    if !unsafe { host_ok(h) } {
        return -1;
    }
    HOST.store(h as *mut UsbSoundHost, Ordering::Release);
    0
}

extern "efiapi" fn t_plan(dev: *const UsbDevInfo, cfg: *const u8, cfg_len: usize, out: *mut UsbSoundPlan) -> i32 {
    let Some(h) = host() else { return PLAN_FAILED };
    if dev.is_null() || cfg.is_null() || out.is_null() || cfg_len == 0 || cfg_len > MAX_CFG {
        return PLAN_FAILED;
    }
    // SAFETY: 호스트가 준 서술자 바이트(`cfg_len` 개, 읽기만)
    let cfg = unsafe { core::slice::from_raw_parts(cfg, cfg_len) };
    match crate::make_plan(cfg, &mut HostCtl(h)) {
        Some(p) => {
            // SAFETY: 널이 아니면 호스트가 준 쓸 수 있는 계획 한 칸
            unsafe { out.write(p) };
            PLAN_OK
        }
        None => PLAN_NOT_MINE,
    }
}

fn plan_ref<'a>(p: *const UsbSoundPlan) -> Option<&'a UsbSoundPlan> {
    // SAFETY: 널이 아니면 호스트가 준 계획 한 칸 (`plan` 이 썼던 것)
    if p.is_null() { None } else { Some(unsafe { &*p }) }
}

extern "efiapi" fn t_start(p: *const UsbSoundPlan) -> i64 {
    let (Some(h), Some(p)) = (host(), plan_ref(p)) else { return -1 };
    match seq::start(p, &mut HostCtl(h)) {
        Ok(r) => i64::from(r),
        Err(c) => -(0x100 + i64::from(c)),
    }
}

extern "efiapi" fn t_stop(p: *const UsbSoundPlan) -> i32 {
    let (Some(h), Some(p)) = (host(), plan_ref(p)) else { return -1 };
    match seq::stop(p, &mut HostCtl(h)) {
        Ok(()) => 0,
        Err(c) => -(0x100 + i32::from(c)),
    }
}

extern "efiapi" fn t_mute(p: *const UsbSoundPlan, on: u32) -> i32 {
    let (Some(h), Some(p)) = (host(), plan_ref(p)) else { return -1 };
    i32::from(seq::mute(p, on != 0, &mut HostCtl(h)))
}

/// 정적 표 감싸개 (`UsbSoundApi` 는 포인터를 가져 그대로는 정적 값이 될 수 없다)
#[repr(transparent)]
pub struct Table(pub UsbSoundApi);
// SAFETY: 표 안의 포인터는 이미지 안 상수(이름·장치 표)를 가리키고 바뀌지 않는다.
unsafe impl Sync for Table {}

/// USB 오디오 블록 함수 표 v1
pub static TABLE: Table = Table(UsbSoundApi {
    magic: DRV_MAGIC,
    abi_version: ABI_V1,
    size: core::mem::size_of::<UsbSoundApi>() as u32,
    class: CLASS_SOUND,
    drv_version: DRV_VERSION,
    _pad: 0,
    name: NAME.as_ptr(),
    name_len: NAME.len(),
    ids: IDS.as_ptr(),
    ids_len: IDS.len(),
    bar: 0,
    dma_below_4g: 0,
    bar_uc_bytes: 0,
    dma_bytes: 0,
    variant: VARIANT_USB_AUDIO,
    _vpad: 0,
    open: t_open,
    plan: t_plan,
    start: t_start,
    stop: t_stop,
    mute: t_mute,
    reserved: [0; 16],
});

const _: () = assert!(USB_SOUND_FNS == 5);

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    &TABLE.0 as *const UsbSoundApi as usize
}

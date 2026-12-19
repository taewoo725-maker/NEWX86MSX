// made in Kim.T.W. 수정일 : 2026-12-19
//! 연결부: X86MSX(호스트)의 소리 함수 표([`drvabi::sound::SoundHost`])로 verb 를 보내고, 소리 블록 함수 표([`SoundApi`])를 내준다.
//!
//! - 호스트는 부팅(메인 코어)·reopen·끝내기에서만 `open`·`probe`·`init`·`close` 를 부른다. 소리가 나는 동안(프레임·링 쓰기)은 절대 안 부른다.
//! - 블록 상태는 호스트 표 주소 하나뿐 (정적 메모리, 할당자 없음).

use core::sync::atomic::{AtomicPtr, Ordering};

use drvabi::sound::{CodecInfo, PROBE_EXACT, PROBE_NO, PinInfo, SOUND_FNS, SoundApi, SoundHost, SoundPlan, VERB_FORBIDDEN};
use drvabi::{ABI_V1, CLASS_SOUND, DRV_MAGIC, DrvFiles, HOST_MAGIC, PciId};

use crate::{VID, amp, amps_for};

/// 이 블록의 판 (`ALC298_v1`)
pub const DRV_VERSION: u32 = 1;
/// 블록 이름 (이미지 안)
pub const NAME: &str = "Realtek ALC298 speaker amps (LG gram, Galaxy Book)";
/// 맡는 코덱 (벤더:장치)
pub static IDS: [PciId; 1] = [PciId { vendor: 0x10EC, device: 0x0298 }];

/// `open` 이 받아 둔 호스트 표 (없으면 널)
pub static HOST: AtomicPtr<SoundHost> = AtomicPtr::new(core::ptr::null_mut());

/// 호스트 표가 v1 이상인가 (표지·판·크기)
///
/// # Safety
/// `h` 는 널이거나 읽을 수 있는 호스트 표(앞 12 바이트 이상)여야 한다.
pub unsafe fn host_ok(h: *const SoundHost) -> bool {
    if h.is_null() {
        return false;
    }
    // SAFETY: 널이 아닌 호스트 표 — 앞 세 칸(표지·판·크기)만 먼저 읽는다.
    let (m, v, s) = unsafe { ((*h).magic, (*h).abi_version, (*h).size) };
    m == HOST_MAGIC && v >= ABI_V1 && s as usize >= core::mem::size_of::<SoundHost>()
}

fn host<'a>() -> Option<&'a SoundHost> {
    let h = HOST.load(Ordering::Acquire);
    // SAFETY: `t_open` 가 `host_ok` 로 확인해 둔 표 (호스트가 끝까지 산다)
    if unsafe { host_ok(h) } { Some(unsafe { &*h }) } else { None }
}

fn info<'a>(c: *const CodecInfo) -> Option<&'a CodecInfo> {
    // SAFETY: 널이 아니면 호스트가 준 코덱 정보 한 칸
    if c.is_null() { None } else { Some(unsafe { &*c }) }
}

extern "efiapi" fn t_open(h: *const SoundHost, _files: *const DrvFiles) -> i32 {
    // SAFETY: 호스트가 준 표 — `host_ok` 가 앞 칸만 먼저 본다
    if !unsafe { host_ok(h) } {
        return -1;
    }
    HOST.store(h as *mut SoundHost, Ordering::Release);
    0
}

extern "efiapi" fn t_probe(c: *const CodecInfo) -> u32 {
    match info(c) {
        Some(c) if amps_for(c.vid, c.ssid).is_some() => PROBE_EXACT,
        _ => PROBE_NO,
    }
}

/// 앰프 `n` 개 켜기·끄기를 호스트의 COEF 쓰기로. 금지·예산 오류(-2·-3)가 나오면 그 뒤 쓰기는 보내지 않고 음수를 돌려준다
/// (응답 없음 -1 은 내장 표처럼 무시하고 계속 — 내장 `run_steps` 도 응답을 안 본다).
fn run(on: bool, n: usize) -> i32 {
    let Some(h) = host() else { return -1 };
    let mut stop = 0i32;
    let mut f = |i: u16, v: u16| {
        if stop == 0 {
            let r = (h.coef_write)(h.ctx, i, v);
            if r <= VERB_FORBIDDEN {
                stop = r;
            }
        }
    };
    if on { amp::on(n, &mut f) } else { amp::off(n, &mut f) }
    stop
}

extern "efiapi" fn t_init(c: *const CodecInfo, plan: *mut SoundPlan) -> i32 {
    let Some(c) = info(c) else { return -1 };
    let Some(n) = amps_for(c.vid, c.ssid) else { return -2 };
    if !plan.is_null() {
        // SAFETY: 널이 아니면 호스트가 준 쓸 수 있는 계획 한 칸 (되풀이 자료 없음으로 채운다)
        unsafe { plan.write(SoundPlan::EMPTY) };
    }
    run(true, usize::from(n))
}

extern "efiapi" fn t_pick_pins(_c: *const CodecInfo, _pins: *const PinInfo, _n: u32, _order: *mut u8) -> u32 {
    0
}

extern "efiapi" fn t_after_paths(_c: *const CodecInfo, _used: *const PinInfo, _n: u32) -> i32 {
    0
}

extern "efiapi" fn t_close(c: *const CodecInfo) -> i32 {
    let Some(c) = info(c) else { return -1 };
    let Some(n) = amps_for(c.vid, c.ssid) else { return -2 };
    run(false, usize::from(n))
}

/// 정적 표 감싸개 (`SoundApi` 는 포인터를 가져 그대로는 정적 값이 될 수 없다)
#[repr(transparent)]
pub struct Table(pub SoundApi);
// SAFETY: 표 안의 포인터는 이미지 안 상수(이름·장치 표)를 가리키고 바뀌지 않는다.
unsafe impl Sync for Table {}

/// 소리 블록 함수 표 v1
pub static TABLE: Table = Table(SoundApi {
    magic: DRV_MAGIC,
    abi_version: ABI_V1,
    size: core::mem::size_of::<SoundApi>() as u32,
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
    open: t_open,
    probe: t_probe,
    init: t_init,
    pick_pins: t_pick_pins,
    after_paths: t_after_paths,
    close: t_close,
    reserved: [0; 16],
});

const _: () = assert!(SOUND_FNS == 6 && VID == 0x10EC_0298);

/// 진입점 몸통: 표지·판을 보고 표 주소를 돌려준다 (0 = 못 함)
pub fn entry(magic: u64, host_abi: u64) -> usize {
    if magic != drvabi::ENTRY_MAGIC || host_abi < u64::from(ABI_V1) {
        return 0;
    }
    &TABLE.0 as *const SoundApi as usize
}

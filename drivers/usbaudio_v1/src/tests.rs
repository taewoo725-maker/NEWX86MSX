// made in Kim.T.W. 수정일 : 2026-12-19
//! USBAUDIO_v1 블록 시험 (호스트): 가짜 호스트 표 뒤에서 `plan`·`start`·`stop`·`mute` 가 보내는 요청과 돌려주는 계획을 확인한다.
//! (`usb-host` 내장 해석과 요청 열·계획이 같다는 증명은 `drvmgr` 의 `usbsound` 시험)

use crate::abi::{self, TABLE};
use crate::fixtures::*;
use drvabi::usbsound::*;
use drvabi::{ABI_V1, CLASS_SOUND, Ctx, DRV_MAGIC, ENTRY_MAGIC, HOST_MAGIC};
use std::sync::Mutex;
use std::vec::Vec;

/// 블록 상태가 정적 하나라 시험은 한 번에 하나씩
static SERIAL: Mutex<()> = Mutex::new(());

struct Fake {
    log: Vec<(u8, u8, u16, u16, Vec<u8>)>,
    /// 이 번호째 요청부터 돌려줄 값
    fail_from: Option<(usize, i32)>,
}

extern "efiapi" fn ctl(c: Ctx, rt: u8, rq: u8, v: u16, i: u16, buf: *mut u8, len: u16, _t: u32) -> i32 {
    // SAFETY: 시험이 만든 상자 주소
    let m = unsafe { &mut *(c as *mut Fake) };
    if let Some((n, r)) = m.fail_from
        && m.log.len() >= n
    {
        return r;
    }
    let data = if rt & 0x80 == 0 {
        // SAFETY: 블록이 준 읽을 수 있는 `len` 바이트
        unsafe { core::slice::from_raw_parts(buf, usize::from(len)) }.to_vec()
    } else {
        // UAC2 RANGE: 한 범위 48000 고정 (2바이트 개수 질문이면 개수만)
        let mut out = std::vec![0u8; usize::from(len)];
        if rq == 2 && len >= 2 {
            out[0] = 1;
            if len >= 14 {
                out[2..6].copy_from_slice(&48_000u32.to_le_bytes());
                out[6..10].copy_from_slice(&48_000u32.to_le_bytes());
            }
        }
        // 클록 GET_CUR
        if rq == 1 && len == 4 {
            out.copy_from_slice(&48_000u32.to_le_bytes());
        }
        // SAFETY: 블록이 준 쓸 수 있는 `len` 바이트
        unsafe { core::ptr::copy_nonoverlapping(out.as_ptr(), buf, out.len()) };
        Vec::new()
    };
    m.log.push((rt, rq, v, i, data));
    i32::from(len)
}
extern "efiapi" fn ms(_c: Ctx) -> u32 {
    0
}
extern "efiapi" fn log(_c: Ctx, _p: *const u8, _n: usize) {}

fn host(m: &mut Fake) -> UsbSoundHost {
    UsbSoundHost { magic: HOST_MAGIC, abi_version: ABI_V1, size: core::mem::size_of::<UsbSoundHost>() as u32, _pad: 0, ctx: m as *mut Fake as Ctx, ctl, ms, log, fatal: log, reserved: [0; 16] }
}

fn fake() -> Fake {
    Fake { log: Vec::new(), fail_from: None }
}

fn plan_of(cfg: &[u8]) -> (i32, UsbSoundPlan) {
    let mut p = UsbSoundPlan::default();
    let dev = UsbDevInfo { vid: 0x1234, pid: 0x5678, bcd_usb: 0x200, speed: 3, ..UsbDevInfo::default() };
    let r = (TABLE.0.plan)(&dev, cfg.as_ptr(), cfg.len(), &mut p);
    (r, p)
}

#[test]
fn entry_gives_table_and_refuses_firmware_run() {
    assert_eq!(abi::entry(0, 0), 0, "펌웨어가 실수로 실행");
    assert_eq!(abi::entry(ENTRY_MAGIC, 0), 0);
    let t = abi::entry(ENTRY_MAGIC, 1);
    assert_eq!(t, &TABLE.0 as *const _ as usize);
    let a = &TABLE.0;
    assert_eq!((a.magic, a.class, a.variant, a.bar, a.dma_bytes, a.size as usize), (DRV_MAGIC, CLASS_SOUND, VARIANT_USB_AUDIO, 0, 0, core::mem::size_of::<UsbSoundApi>()));
}

#[test]
fn uac1_plan_start_mute_stop() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = fake();
    let h = host(&mut m);
    assert_eq!((TABLE.0.open)(&h, core::ptr::null()), 0);
    let (r, p) = plan_of(&uac1_speaker());
    assert_eq!(r, PLAN_OK);
    assert_eq!((p.version, p.iface, p.alt, p.ep, p.max_packet, p.rate, p.channels, p.subslot, p.bits), (1, 1, 1, 0x01, 196, 48_000, 2, 2, 16));
    assert!(p.flags & F_EXACT != 0 && p.flags & F_SR_CONTROL != 0);
    assert_eq!((p.mute_unit, p.mute_bits, p.clock), (2, 1, 0));
    assert!(m.log.is_empty(), "UAC1 은 협상 요청이 없다");
    assert_eq!((TABLE.0.start)(&p), 48_000);
    assert_eq!(m.log.len(), 3, "SET_INTERFACE → 끝점 표본율 SET → GET");
    assert_eq!((m.log[0].0, m.log[0].1, m.log[0].2, m.log[0].3), (0x01, 11, 1, 1));
    m.log.clear();
    assert_eq!((TABLE.0.mute)(&p, 1), 1);
    assert_eq!(m.log.len(), 1);
    assert_eq!((TABLE.0.stop)(&p), 0);
    assert_eq!(m.log.last().map(|l| (l.1, l.2, l.3)), Some((11, 0, 1)), "대체 설정 0");
}

#[test]
fn uac2_negotiates_clock_range_then_starts_with_selector_and_clock() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = fake();
    let h = host(&mut m);
    assert_eq!((TABLE.0.open)(&h, core::ptr::null()), 0);
    let (r, p) = plan_of(&uac2_hs());
    assert_eq!(r, PLAN_OK);
    assert_eq!(m.log.len(), 2, "RANGE 2바이트 → 전체");
    assert_eq!((p.version, p.clock, p.selector, p.selector_pin, p.fb_ep, p.rate), (2, 10, 11, 1, 0x81, 48_000));
    assert!(p.flags & F_CLOCK_PROG != 0);
    m.log.clear();
    assert_eq!((TABLE.0.start)(&p), 48_000);
    let reqs: Vec<(u8, u8)> = m.log.iter().map(|l| (l.0, l.1)).collect();
    assert_eq!(reqs, [(0x21, 1), (0x21, 1), (0xA1, 1), (0x01, 11)], "선택기 → 클록 SET → GET → SET_INTERFACE");
}

#[test]
fn microphone_is_not_mine_and_bad_input_fails() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = fake();
    let h = host(&mut m);
    assert_eq!((TABLE.0.open)(&h, core::ptr::null()), 0);
    assert_eq!(plan_of(&uac1_microphone()).0, PLAN_NOT_MINE);
    let mut p = UsbSoundPlan::default();
    let dev = UsbDevInfo::default();
    assert_eq!((TABLE.0.plan)(&dev, core::ptr::null(), 0, &mut p), PLAN_FAILED);
    let big = std::vec![0u8; MAX_CFG + 1];
    assert_eq!((TABLE.0.plan)(&dev, big.as_ptr(), big.len(), &mut p), PLAN_FAILED);
}

#[test]
fn host_errors_become_failures() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let mut m = fake();
    let h = host(&mut m);
    assert_eq!((TABLE.0.open)(&h, core::ptr::null()), 0);
    let (_, p) = plan_of(&uac1_speaker());
    // 첫 요청(SET_INTERFACE)이 실패 → start 실패
    m.fail_from = Some((0, CTL_BUDGET));
    assert!((TABLE.0.start)(&p) < 0);
    m.fail_from = Some((0, CTL_DEV_BASE - 6));
    assert_eq!((TABLE.0.start)(&p), -(0x100 + 6), "STALL 6 은 장치 오류로");
    // 표본율 요청(둘째부터)이 실패해도 start 는 고른 표본율로 성공 (고정 표본율 장치)
    m.fail_from = Some((1, CTL_DEV_BASE - 6));
    assert_eq!((TABLE.0.start)(&p), 48_000);
    // 호스트가 없으면 (open 안 함) 실패
    abi::HOST.store(core::ptr::null_mut(), core::sync::atomic::Ordering::Release);
    assert!((TABLE.0.start)(&p) < 0);
    assert_eq!(plan_of(&uac1_speaker()).0, PLAN_FAILED);
}

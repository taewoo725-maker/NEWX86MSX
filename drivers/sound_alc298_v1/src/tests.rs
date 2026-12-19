// made in Kim.T.W. 수정일 : 2026-12-19
//! ALC298_v1 블록 시험 (호스트): 가짜 호스트 표 뒤에서 `probe`·`init`·`close` 가 보내는 verb 수와 모양을 확인한다.
//! (내장 표와 verb 열이 바이트까지 같다는 증명은 `hal` 의 `verb_trace` 시험 — 71 개 기록과 견줌)

use crate::abi::{self, TABLE};
use drvabi::sound::*;
use drvabi::{ABI_V1, CLASS_SOUND, Ctx, DRV_MAGIC, ENTRY_MAGIC, HOST_MAGIC};
use std::sync::Mutex;
use std::vec::Vec;

/// 블록 상태가 정적 하나라 시험은 한 번에 하나씩
static SERIAL: Mutex<()> = Mutex::new(());

struct Fake {
    verbs: Vec<(u8, u32)>,
    /// 이 번호째 verb 부터 돌려줄 값 (None = 늘 0)
    fail_from: Option<(usize, i32)>,
    delays: u32,
}

fn f<'a>(c: Ctx) -> &'a mut Fake {
    // SAFETY: 시험이 만든 상자 주소
    unsafe { &mut *(c as *mut Fake) }
}
extern "efiapi" fn verb(c: Ctx, nid: u8, payload: u32, resp: *mut u32) -> i32 {
    let m = f(c);
    if let Some((n, r)) = m.fail_from {
        if m.verbs.len() >= n {
            return r;
        }
    }
    if verb_forbidden(payload) {
        return VERB_FORBIDDEN;
    }
    m.verbs.push((nid, payload));
    // SAFETY: 블록이 준 쓸 수 있는 칸
    unsafe { resp.write(0) };
    0
}
extern "efiapi" fn coef(c: Ctx, index: u16, value: u16) -> i32 {
    let mut r = 0u32;
    let a = verb(c, 0x20, 0x5_0000 | u32::from(index), &mut r);
    if a != 0 {
        return a;
    }
    verb(c, 0x20, 0x4_0000 | u32::from(value), &mut r)
}
extern "efiapi" fn delay(c: Ctx, us: u32) {
    f(c).delays += us;
}
extern "efiapi" fn ms(_c: Ctx) -> u32 {
    0
}
extern "efiapi" fn log(_c: Ctx, _p: *const u8, _n: usize) {}

fn host(m: &mut Fake) -> SoundHost {
    SoundHost { magic: HOST_MAGIC, abi_version: ABI_V1, size: core::mem::size_of::<SoundHost>() as u32, _pad: 0, ctx: m as *mut Fake as Ctx, verb, coef_write: coef, delay_us: delay, ms, log, fatal: log, reserved: [0; 16] }
}

fn fake() -> Fake {
    Fake { verbs: Vec::new(), fail_from: None, delays: 0 }
}

fn ci(ssid: u32) -> CodecInfo {
    CodecInfo { cad: 0, afg: 1, _pad: [0; 2], vid: 0x10EC_0298, ssid, rev: 0, gpio_count: 0 }
}

#[test]
fn table_header_is_sound_v1() {
    let t = &TABLE.0;
    assert_eq!((t.magic, t.abi_version, t.class), (DRV_MAGIC, 1, CLASS_SOUND));
    assert_eq!(t.size as usize, core::mem::size_of::<SoundApi>());
    assert_eq!((t.bar, t.dma_below_4g, t.bar_uc_bytes, t.dma_bytes), (0, 0, 0, 0));
    assert_eq!(abi::entry(ENTRY_MAGIC, 1), &TABLE.0 as *const SoundApi as usize);
    assert_eq!(abi::entry(0, 1), 0);
    assert_eq!(abi::entry(ENTRY_MAGIC, 0), 0);
    assert_eq!(abi::IDS[0].vendor, 0x10EC);
}

#[test]
fn probe_scores() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = &TABLE.0;
    for (ssid, _, _) in crate::QUIRKS {
        assert_eq!((t.probe)(&ci(ssid)), PROBE_EXACT, "{ssid:08X}");
    }
    // 같은 코덱, 다른 PC
    assert_eq!((t.probe)(&ci(0x17AA_383A)), PROBE_NO);
    // 다른 코덱 (ALC230·ALC236 는 블록 없이 일반 경로)
    let mut c = ci(0x1854_051E);
    c.vid = 0x10EC_0230;
    assert_eq!((t.probe)(&c), PROBE_NO);
    c.vid = 0x10EC_0236;
    assert_eq!((t.probe)(&c), PROBE_NO);
    assert_eq!((t.probe)(core::ptr::null()), PROBE_NO);
}

#[test]
fn init_close_verb_counts() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = &TABLE.0;
    for (ssid, n, _) in crate::QUIRKS {
        let mut m = fake();
        let h = host(&mut m);
        assert_eq!((t.open)(&h, core::ptr::null()), 0);
        let mut plan = SoundPlan::EMPTY;
        plan.hp_in_n = 7; // 블록이 비워야 한다
        assert_eq!((t.init)(&ci(ssid), &mut plan), 0);
        assert!(plan.is_empty());
        assert_eq!(m.verbs.len(), if n == 4 { 524 } else { 280 }, "{ssid:08X} init");
        assert!(m.verbs.iter().all(|v| v.0 == 0x20), "앰프 단계는 노드 0x20 COEF 만");
        m.verbs.clear();
        assert_eq!((t.close)(&ci(ssid)), 0);
        assert_eq!(m.verbs.len(), if n == 4 { 56 } else { 28 }, "{ssid:08X} close");
        assert_eq!(m.delays, 0, "지연 없음 (내장 표와 같다)");
    }
}

#[test]
fn bad_host_and_unknown_ssid() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = &TABLE.0;
    let mut m = fake();
    let mut h = host(&mut m);
    h.magic = 0;
    assert!((t.open)(&h, core::ptr::null()) < 0);
    assert!((t.open)(core::ptr::null(), core::ptr::null()) < 0);
    let h = host(&mut m);
    assert_eq!((t.open)(&h, core::ptr::null()), 0);
    let mut plan = SoundPlan::EMPTY;
    assert!((t.init)(&ci(0x17AA_383A), &mut plan) < 0);
    assert!((t.close)(&ci(0x17AA_383A)) < 0);
    assert!((t.init)(core::ptr::null(), &mut plan) < 0);
    assert!(m.verbs.is_empty());
}

#[test]
fn budget_error_stops_the_block_quickly() {
    let _g = SERIAL.lock().unwrap_or_else(|e| e.into_inner());
    let t = &TABLE.0;
    let mut m = fake();
    m.fail_from = Some((100, VERB_BUDGET));
    let h = host(&mut m);
    assert_eq!((t.open)(&h, core::ptr::null()), 0);
    let mut plan = SoundPlan::EMPTY;
    assert_eq!((t.init)(&ci(0x1854_051E), &mut plan), VERB_BUDGET);
    assert_eq!(m.verbs.len(), 100, "예산 끝 뒤에는 더 보내려고 하지 않는다");
    // 응답 없음(-1)은 내장 표처럼 계속
    let mut m = fake();
    m.fail_from = Some((0, VERB_NO_REPLY));
    let h = host(&mut m);
    assert_eq!((t.open)(&h, core::ptr::null()), 0);
    assert_eq!((t.init)(&ci(0x1854_051E), &mut plan), 0);
}

// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 오디오 블록(`DRV\SOUND\USBAUDIO\`, `drvabi::usbsound`)과 내장 USB 오디오(`xhci/audio.rs`)를 잇는 호스트 쪽 — 계산만 한다 (호스트에서 시험).
//!
//! - [`set_hook`]·[`hook`]: 셸이 부팅 때 한 번 거는 블록 묶음. 안 걸면 지금까지와 똑같이 내장 해석만 쓴다.
//! - [`CtlBridge`]: 장치의 EP0([`uac::Control`])를 블록에게 주는 제어 전송 길([`UsbCtl`])로.
//! - [`plan_to_fn`]: 블록이 돌려준 끝점 계획을 **검사**하고 내장 `UsbAudio` 가 쓰는 `AudioFn`·`Plan` 으로 (등시성 일정은 그대로 내장 코드가 짠다 — 블록은 숫자만 준다).
//!   검사에 걸리면 블록을 안 쓰고 내장 해석으로 간다.
//! - [`plan_from_fn`]: 반대 방향 (내장 해석 결과 → 계획 칸) — 시험에서 두 길이 같은 계획을 내는지 견줄 때 쓴다.

use core::cell::UnsafeCell;

use drvabi::usbsound::{CTL_DEV_BASE, F_CLOCK_PROG, F_EXACT, F_SR_CONTROL, UsbCtl, UsbSoundHook, UsbSoundPlan};
use usb_host::uac::{self, AudioFn, Choice, Entity, FbEp, OutAlt, Plan, Rates, Version};

struct HookCell(UnsafeCell<Option<&'static dyn UsbSoundHook>>);
// SAFETY: 부팅 진입점(BSP, USB 열거·IO 코어가 돌기 전)에서만 쓰고, 그 뒤로는 읽기뿐이다 (`set_hook` 의 약속).
unsafe impl Sync for HookCell {}

static HOOK: HookCell = HookCell(UnsafeCell::new(None));

/// USB 오디오 블록 묶음을 건다 (`None` = 뺌).
///
/// # Safety
/// 메인 코어(BSP)에서, USB 열거(`Xhci::enumerate`)가 시작되기 전에, IO 코어가 돌기 전에만 불러야 한다.
#[allow(unsafe_code)]
pub unsafe fn set_hook(h: Option<&'static dyn UsbSoundHook>) {
    // SAFETY: 부르는 쪽의 약속 (아직 아무도 읽지 않는다)
    unsafe { *HOOK.0.get() = h };
}

/// 걸어 둔 블록 묶음
#[allow(unsafe_code)]
pub fn hook() -> Option<&'static dyn UsbSoundHook> {
    // SAFETY: 쓰기는 부팅 때 한 번뿐 — 그 뒤로는 읽기뿐
    unsafe { *HOOK.0.get() }
}

/// 제어 전송 길에 ms 시계를 더한 것 (`xhci/audio.rs` 의 `Ep0` 가 구현, 시험은 가짜)
pub trait MsClock {
    fn ms(&mut self) -> u32;
}

/// 장치의 EP0 를 블록에게 주는 길로 (`ctl` 의 요청 8 바이트를 만들어 `uac::Control` 로)
pub struct CtlBridge<'a, C: uac::Control + MsClock>(pub &'a mut C);

impl<C: uac::Control + MsClock> UsbCtl for CtlBridge<'_, C> {
    fn ctl(&mut self, req_type: u8, req: u8, value: u16, index: u16, buf: &mut [u8], _timeout_ms: u32) -> i32 {
        let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), (buf.len() as u16).to_le_bytes());
        let setup = [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]];
        let r = if req_type & 0x80 != 0 { self.0.inp(setup, buf) } else { self.0.out(setup, buf) };
        match r {
            Ok(()) => buf.len() as i32,
            Err(c) => CTL_DEV_BASE - i32::from(c),
        }
    }
    fn ms(&mut self) -> u32 {
        self.0.ms()
    }
}

/// 블록이 돌려준 계획이 말이 되는가 (범위 검사 — 블록이 이상한 숫자를 줘도 등시성 일정·DMA 가 망가지지 않게)
pub fn plan_sane(p: &UsbSoundPlan) -> Result<(), &'static str> {
    if !(1..=2).contains(&p.version) {
        return Err("version");
    }
    if p.config_value == 0 {
        return Err("config");
    }
    if p.ep & 0x80 != 0 || p.ep & 0x0F == 0 {
        return Err("ep");
    }
    if p.sync > 3 || p.max_packet == 0 || p.max_packet > 1024 || p.burst > 15 || p.mult > 2 || !(1..=16).contains(&p.interval) {
        return Err("ep_shape");
    }
    if p.fb_ep != 0 && (p.fb_ep & 0x80 == 0 || p.fb_ep & 0x0F == 0 || !(3..=16).contains(&p.fb_max_packet) || !(1..=16).contains(&p.fb_interval)) {
        return Err("feedback");
    }
    if !(8_000..=384_000).contains(&p.rate) || !(1..=8).contains(&p.channels) || !(1..=4).contains(&p.subslot) || p.bits == 0 || u16::from(p.bits) > u16::from(p.subslot) * 8 {
        return Err("pcm");
    }
    if p.mute_bits > 7 || (p.mute_unit == 0 && p.mute_bits != 0) {
        return Err("mute");
    }
    Ok(())
}

/// 계획 → 내장 `UsbAudio` 가 쓰는 `AudioFn`(대체 설정 하나)·`Plan`. 검사에 걸리면 `Err(까닭 한 낱말)`.
pub fn plan_to_fn(p: &UsbSoundPlan) -> Result<(AudioFn, Plan), &'static str> {
    plan_sane(p)?;
    let fb = (p.fb_ep != 0).then_some(FbEp { addr: p.fb_ep, max_packet: p.fb_max_packet, interval: p.fb_interval, refresh: p.fb_refresh });
    let mut a = OutAlt::default();
    (a.iface, a.alt, a.ep, a.max_packet, a.burst, a.mult, a.interval, a.sync, a.fb) = (p.iface, p.alt, p.ep, p.max_packet, p.burst, p.mult, p.interval, p.sync, fb);
    (a.channels, a.subslot, a.bits, a.sr_control) = (p.channels, p.subslot, p.bits, p.flags & F_SR_CONTROL != 0);
    let mut f = AudioFn {
        version: if p.version == 2 { Version::V2 } else { Version::V1 },
        config_value: p.config_value,
        ac_iface: p.ac_iface,
        alts: [OutAlt::default(); 8],
        n_alts: 1,
        ents: [Entity::default(); 24],
        n_ents: 0,
        skipped: 0,
    };
    f.alts[0] = a;
    // 클록 원천 하나만 (내장 시작 순서가 "클록을 바꿀 수 있나"를 이 개체의 bmControls 로 본다 — 블록이 실패해 내장 순서로 돌아갈 때 필요)
    if p.clock != 0 {
        f.ents[0] = Entity { id: p.clock, subtype: uac::AC_CLOCK_SOURCE, bits: if p.flags & F_CLOCK_PROG != 0 { 0x0300 } else { 0 }, ..Entity::default() };
        f.n_ents = 1;
    }
    let plan = Plan {
        choice: Choice { index: 0, rate: p.rate, exact: p.flags & F_EXACT != 0 },
        clock: (p.clock != 0).then_some(p.clock),
        selector: (p.selector != 0).then_some((p.selector, p.selector_pin)),
        mute: (p.mute_unit != 0).then_some((p.mute_unit, p.mute_bits)),
        clock_rates: Rates::default(),
    };
    Ok((f, plan))
}

/// 내장 해석 결과 → 계획 칸 (블록의 `fill_plan` 과 같은 칸 채우기 — 시험에서 두 길을 견주는 데 쓴다)
pub fn plan_from_fn(f: &AudioFn, p: &Plan) -> UsbSoundPlan {
    let a = f.alt(&p.choice);
    let mut o = UsbSoundPlan {
        version: if f.version == Version::V2 { 2 } else { 1 },
        config_value: f.config_value,
        ac_iface: f.ac_iface,
        iface: a.iface,
        alt: a.alt,
        ep: a.ep,
        sync: a.sync,
        max_packet: a.max_packet,
        burst: a.burst,
        mult: a.mult,
        interval: a.interval,
        rate: p.choice.rate,
        channels: a.channels,
        subslot: a.subslot,
        bits: a.bits,
        ..UsbSoundPlan::default()
    };
    if p.choice.exact {
        o.flags |= F_EXACT;
    }
    if a.sr_control {
        o.flags |= F_SR_CONTROL;
    }
    if a.max_packets_only {
        o.flags |= drvabi::usbsound::F_MAX_PACKETS_ONLY;
    }
    if let Some(fb) = a.fb {
        (o.fb_ep, o.fb_interval, o.fb_refresh, o.fb_max_packet) = (fb.addr, fb.interval, fb.refresh, fb.max_packet);
    }
    if let Some(c) = p.clock {
        o.clock = c;
        if f.clock_programmable(c) {
            o.flags |= F_CLOCK_PROG;
        }
    }
    if let Some((s, pin)) = p.selector {
        (o.selector, o.selector_pin) = (s, pin);
    }
    if let Some((u, b)) = p.mute {
        (o.mute_unit, o.mute_bits) = (u, b);
    }
    o
}


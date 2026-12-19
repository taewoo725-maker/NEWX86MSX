// made in Kim.T.W. 수정일 : 2026-12-19
//! 소리 드라이버 블록 USBAUDIO_v1 (USB 변형) — USB Audio Class 1·2 재생 장치의 **준비**를 얼린 판으로 옮긴 것.
//!
//! 하는 일 (`usb-host/src/uac.rs` 0.5.8 과 같은 요청·같은 차례): 설정 서술자 해석 → 재생 대체 설정·표본율 고르기(48 kHz·16비트·스테레오 우선)
//! → UAC2 클록 RANGE 협상 → 음 끄기 단위 찾기 → 끝점 계획([`UsbSoundPlan`]) 돌려주기. 시작(`start`)·멈춤·음 끄기도 같은 순서.
//! 하지 않는 일: 등시성 일정(TD·도어벨·피드백 속도 맞춤)·패킷 만들기·재샘플링 — 호스트가 쥔다 (블록이 소리 길에 손댈 방법이 없다).
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `USBAUDIO_v2` 를 새로 만들어 `_v1` 옆에 둔다.
#![no_std]
#![deny(unsafe_code)]

#[cfg(any(test, feature = "fixtures"))]
extern crate std;

pub mod desc;
pub mod seq;
pub mod uac;
#[allow(unsafe_code)]
pub mod abi;
#[cfg(any(test, feature = "fixtures"))]
pub mod fixtures;

use drvabi::usbsound::{F_CLOCK_PROG, F_EXACT, F_MAX_PACKETS_ONLY, F_SR_CONTROL, UsbSoundPlan};

/// 서술자 해석 결과를 계획 칸으로 (호스트가 이 칸으로 등시성 일정을 짠다)
pub fn fill_plan(f: &uac::AudioFn, p: &uac::Plan) -> UsbSoundPlan {
    let a = f.alt(&p.choice);
    let mut o = UsbSoundPlan {
        version: if f.version == uac::Version::V2 { 2 } else { 1 },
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
        o.flags |= F_MAX_PACKETS_ONLY;
    }
    if let Some(fb) = a.fb {
        o.fb_ep = fb.addr;
        o.fb_interval = fb.interval;
        o.fb_refresh = fb.refresh;
        o.fb_max_packet = fb.max_packet;
    }
    if let Some(clk) = p.clock {
        o.clock = clk;
        if f.clock_programmable(clk) {
            o.flags |= F_CLOCK_PROG;
        }
    }
    if let Some((sel, pin)) = p.selector {
        o.selector = sel;
        o.selector_pin = pin;
    }
    if let Some((unit, bits)) = p.mute {
        o.mute_unit = unit;
        o.mute_bits = bits;
    }
    o
}

/// `plan` 의 몸통: 서술자 → 협상 → 계획. `None` = 재생 스트림이 없거나 쓸 대체 설정이 없음 (내 장치가 아님)
pub fn make_plan<C: uac::Control>(cfg: &[u8], c: &mut C) -> Option<UsbSoundPlan> {
    let f = uac::find_audio(cfg)?;
    let p = uac::plan(&f, c)?;
    Some(fill_plan(&f, &p))
}

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;

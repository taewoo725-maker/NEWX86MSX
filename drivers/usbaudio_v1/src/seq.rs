// made in Kim.T.W. 수정일 : 2026-12-19
//! 시작·멈춤·음 끄기 순서 — `usb-host/src/uac.rs`(0.5.8)의 `start`·`stop`·`mute` 와 **같은 요청을 같은 차례로** 보낸다. 다른 점은 입력이
//! `AudioFn`·`Plan` 이 아니라 호스트에게 돌려받은 계획 칸([`UsbSoundPlan`])이라는 것뿐 (블록은 `plan` 과 `start` 사이에 상태를 들고 있지 않는다).

use drvabi::usbsound::{F_CLOCK_PROG, F_SR_CONTROL, UsbSoundPlan};

use crate::desc::set_interface;
use crate::uac::{Control, rate3, set_mute, uac1_get_rate, uac1_set_rate, uac2_get_clock, uac2_set_clock, uac2_set_selector};

fn le24(b: &[u8]) -> u32 {
    u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16)
}

/// 스트림 시작 직전의 장치 준비 → 장치가 실제로 쓰는 표본율. 순서는 `uac::start` 와 같다 (UAC2: 선택기 → 클록 SET → GET → SET_INTERFACE, UAC1: SET_INTERFACE → 끝점 표본율 SET → GET).
/// 표본율 요청의 실패(STALL)는 무시한다. SET_INTERFACE 가 실패하면 `Err(완료 코드)`.
pub fn start<C: Control>(p: &UsbSoundPlan, c: &mut C) -> Result<u32, u8> {
    let want = p.rate;
    let mut got = None;
    let sane = |r: u32| (r != 0 && r.abs_diff(want) <= want / 2).then_some(r);
    if p.version == 2 {
        if p.selector != 0 {
            let _ = c.out(uac2_set_selector(p.selector, p.ac_iface), &[p.selector_pin]);
        }
        if p.clock != 0 {
            if p.flags & F_CLOCK_PROG != 0 {
                let _ = c.out(uac2_set_clock(p.clock, p.ac_iface), &want.to_le_bytes());
            }
            let mut b = [0u8; 4];
            if c.inp(uac2_get_clock(p.clock, p.ac_iface), &mut b).is_ok() {
                got = sane(u32::from_le_bytes(b));
            }
        }
        c.out(set_interface(p.iface, p.alt), &[])?;
    } else {
        c.out(set_interface(p.iface, p.alt), &[])?;
        if p.flags & F_SR_CONTROL != 0 {
            let _ = c.out(uac1_set_rate(p.ep), &rate3(want));
            let mut b = [0u8; 3];
            if c.inp(uac1_get_rate(p.ep), &mut b).is_ok() {
                got = sane(le24(&b));
            }
        }
    }
    Ok(got.unwrap_or(want))
}

/// 대체 설정 0 (끝점을 없애 대역폭을 돌려줌)
pub fn stop<C: Control>(p: &UsbSoundPlan, c: &mut C) -> Result<(), u8> {
    c.out(set_interface(p.iface, 0), &[])
}

/// 기능 단위로 음 끄기·켜기 (채널 비트마다). 장치가 맡았으면 `true`, 방법이 없거나 모두 실패하면 `false`.
pub fn mute<C: Control>(p: &UsbSoundPlan, on: bool, c: &mut C) -> bool {
    if p.mute_unit == 0 {
        return false;
    }
    let mut ok = false;
    for ch in 0..3u8 {
        if p.mute_bits & (1 << ch) != 0 {
            ok |= c.out(set_mute(p.mute_unit, ch, p.ac_iface), &[u8::from(on)]).is_ok();
        }
    }
    ok
}

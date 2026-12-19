// made in Kim.T.W. 수정일 : 2026-12-19
//! 시험용 설정 서술자 (`usb-host/src/uac.rs` 시험의 것을 그대로 옮김 — 호스트 시험에서만 쓰는 `fixtures` 기능, .DRV 에는 들어가지 않는다).

use std::vec::Vec;
use std::vec;

/// 서술자 조각들을 이어 설정 서술자(9바이트 머리 + wTotalLength)로.
pub fn config(parts: &[&[u8]]) -> Vec<u8> {
    let mut v = vec![9, 2, 0, 0, 2, 1, 0, 0x80, 50];
    for p in parts {
        assert_eq!(usize::from(p[0]), p.len(), "bLength");
        v.extend_from_slice(p);
    }
    let n = v.len() as u16;
    v[2..4].copy_from_slice(&n.to_le_bytes());
    v
}

pub fn iface(num: u8, alt: u8, eps: u8, sub: u8, proto: u8) -> Vec<u8> {
    vec![9, 4, num, alt, eps, 1, sub, proto, 0]
}

/// UAC1 스피커: IT(1, USB 스트리밍) → FU(2, 마스터 음 끄기) → OT(3, 스피커). 대체 설정 1 = 48 kHz 16비트 스테레오(+44.1),
/// 2 = 24비트 스테레오 96 kHz 만, 3 = 녹음(IN) — 지원 안 함으로 셈.
pub fn uac1_speaker() -> Vec<u8> {
    let ac = iface(0, 0, 0, 1, 0);
    let hdr = [10u8, 0x24, 1, 0x00, 0x01, 0, 0, 2, 1, 2];
    let it = [12u8, 0x24, 2, 1, 0x01, 0x01, 0, 2, 3, 0, 0, 0];
    let fu = [10u8, 0x24, 6, 2, 1, 1, 0x01, 0x02, 0x02, 0];
    let ot = [9u8, 0x24, 3, 3, 0x01, 0x03, 0, 2, 0];
    let as0 = iface(1, 0, 0, 2, 0);
    let as1 = iface(1, 1, 1, 2, 0);
    let gen1 = [7u8, 0x24, 1, 1, 1, 0x01, 0x00];
    let fmt1 = [14u8, 0x24, 2, 1, 2, 2, 16, 2, 0x80, 0xBB, 0x00, 0x44, 0xAC, 0x00];
    let ep1 = [9u8, 5, 0x01, 0x09, 0xC4, 0x00, 1, 0, 0]; // 적응(10b) 등시성, 196 바이트
    let cse1 = [7u8, 0x25, 1, 0x01, 0, 0, 0];
    let as2 = iface(1, 2, 1, 2, 0);
    let fmt2 = [11u8, 0x24, 2, 1, 2, 3, 24, 1, 0x00, 0x77, 0x01];
    let ep2 = [9u8, 5, 0x01, 0x09, 0x46, 0x02, 1, 0, 0];
    let as3 = iface(2, 1, 1, 2, 0);
    let gen3 = [7u8, 0x24, 1, 4, 1, 0x01, 0x00];
    let fmt3 = [11u8, 0x24, 2, 1, 1, 2, 16, 1, 0x40, 0x1F, 0x00];
    let ep3 = [9u8, 5, 0x82, 0x05, 0x10, 0x00, 1, 0, 0];
    config(&[&ac, &hdr, &it, &fu, &ot, &as0, &as1, &gen1, &fmt1, &ep1, &cse1, &as2, &gen1, &fmt2, &ep2, &cse1, &as3, &gen3, &fmt3, &ep3])
}

/// UAC2 고속 장치: 클록 원천 10(내부 프로그래머블, 표본율 바꿀 수 있음) ← 선택기 11 ← IT 1 → FU 2(채널 1·2 음 끄기) → OT 3.
/// 대체 설정 1 = 32비트 칸 24비트 2채널, 비동기 + 피드백 IN 0x81, 2 = 16비트 2채널.
pub fn uac2_hs() -> Vec<u8> {
    let iad = [8u8, 0x0B, 0, 2, 1, 0, 0x20, 0];
    let ac = iface(0, 0, 0, 1, 0x20);
    let hdr = [9u8, 0x24, 1, 0x00, 0x02, 1, 0, 0, 0];
    let cs = [8u8, 0x24, 0x0A, 10, 0x03, 0x07, 0, 0];
    let sel = [8u8, 0x24, 0x0B, 11, 1, 10, 0x03, 0];
    let it = [17u8, 0x24, 2, 1, 0x01, 0x01, 0, 11, 2, 3, 0, 0, 0, 0, 0, 0, 0];
    let mut fu = vec![18u8, 0x24, 6, 2, 1];
    fu.extend_from_slice(&0u32.to_le_bytes()); // 마스터: 없음
    fu.extend_from_slice(&3u32.to_le_bytes()); // 채널 1 음 끄기
    fu.extend_from_slice(&3u32.to_le_bytes()); // 채널 2 음 끄기
    fu.push(0);
    let ot = [12u8, 0x24, 3, 3, 0x02, 0x03, 0, 2, 11, 0, 0, 0];
    let as0 = iface(1, 0, 0, 2, 0x20);
    let as1 = iface(1, 1, 2, 2, 0x20);
    let asg = [16u8, 0x24, 1, 1, 0, 1, 1, 0, 0, 0, 2, 3, 0, 0, 0, 0];
    let fmt1 = [6u8, 0x24, 2, 1, 4, 24];
    let ep1 = [7u8, 5, 0x01, 0x05, 0x40, 0x00, 1]; // 비동기, 64 바이트, 125 µs
    let cse = [8u8, 0x25, 1, 0, 0, 0, 0, 0];
    let fb1 = [7u8, 5, 0x81, 0x11, 0x04, 0x00, 4]; // 피드백(사용 01), 4 바이트, 1 ms
    let as2 = iface(1, 2, 2, 2, 0x20);
    let fmt2 = [6u8, 0x24, 2, 1, 2, 16];
    let ep2 = [7u8, 5, 0x01, 0x05, 0x20, 0x00, 1];
    config(&[&iad, &ac, &hdr, &cs, &sel, &it, &fu, &ot, &as0, &as1, &asg, &fmt1, &ep1, &cse, &fb1, &as2, &asg, &fmt2, &ep2, &cse, &fb1])
}

/// UAC1 부록 B 의 USB 마이크(표 B-3~B-12 그대로): 녹음뿐 — 재생 설정이 없다.
pub fn uac1_microphone() -> Vec<u8> {
    let ac = [9u8, 4, 0, 0, 0, 1, 1, 0, 0];
    let hdr = [9u8, 0x24, 1, 0x00, 0x01, 0x1E, 0x00, 1, 1];
    let it = [12u8, 0x24, 2, 1, 0x01, 0x02, 0, 1, 0, 0, 0, 0];
    let ot = [9u8, 0x24, 3, 2, 0x01, 0x01, 0, 1, 0];
    let as0 = [9u8, 4, 1, 0, 0, 1, 2, 0, 0];
    let as1 = [9u8, 4, 1, 1, 1, 1, 2, 0, 0];
    let asg = [7u8, 0x24, 1, 2, 1, 0x01, 0x00];
    let fmt = [11u8, 0x24, 2, 1, 1, 2, 16, 1, 0x40, 0x1F, 0x00];
    let ep = [9u8, 5, 0x81, 0x01, 0x10, 0x00, 1, 0, 0];
    let cse = [7u8, 0x25, 1, 0x00, 0, 0, 0];
    config(&[&ac, &hdr, &it, &ot, &as0, &as1, &asg, &fmt, &ep, &cse])
}

/// 흔한 UAC1 USB 소리 어댑터 (3.5 mm 외장 사운드카드 — ESSAGER ES-OTG21 같은 것, **실제 서술자를 본 것이 아니라 그럴듯하게 만든 것**):
/// 재생 = 스테레오 16비트 `rates`(표본율 목록, 끝점이 표본율 컨트롤을 받음, 적응 방식), 녹음 = 모노 16비트 마이크,
/// 기능 단위에 음 끄기·음량(마스터), `with_hid` 면 볼륨 단추용 HID 인터페이스(03/00/00)가 함께 있다.
/// 마이크 입력은 이 호스트가 쓰지 않는다 (재생 대체 설정만 고른다).
pub fn uac1_usb_dongle(rates: &[u32], with_hid: bool) -> Vec<u8> {
    let ac = iface(0, 0, 0, 1, 0);
    let hdr = [10u8, 0x24, 1, 0x00, 0x01, 0x4A, 0x00, 2, 1, 2];
    let it_play = [12u8, 0x24, 2, 1, 0x01, 0x01, 0, 2, 3, 0, 0, 0];
    let fu_play = [10u8, 0x24, 6, 2, 1, 1, 0x03, 0x00, 0x00, 0];
    let ot_phones = [9u8, 0x24, 3, 3, 0x02, 0x03, 0, 2, 0];
    let it_mic = [12u8, 0x24, 2, 4, 0x01, 0x02, 0, 1, 1, 0, 0, 0];
    let fu_mic = [9u8, 0x24, 6, 5, 4, 1, 0x03, 0x00, 0];
    let ot_usb = [9u8, 0x24, 3, 6, 0x01, 0x01, 0, 5, 0];
    // 재생 스트리밍 (인터페이스 1): 대체 설정 0 = 끝점 없음, 1 = 스테레오 16비트
    let as1_0 = iface(1, 0, 0, 2, 0);
    let as1_1 = iface(1, 1, 1, 2, 0);
    let gen1 = [7u8, 0x24, 1, 1, 1, 0x01, 0x00];
    let mut fmt1 = vec![8 + 3 * rates.len() as u8, 0x24, 2, 1, 2, 2, 16, rates.len() as u8];
    for &r in rates {
        fmt1.extend_from_slice(&r.to_le_bytes()[..3]);
    }
    let top = rates.iter().copied().max().unwrap_or(48_000);
    let mps = ((top * 4).div_ceil(1000) + 4) as u16; // 한 프레임 분 + 피드백 여유 4 바이트 (UAC1 적응 끝점 관례)
    let ep1 = [9u8, 5, 0x01, 0x09, mps.to_le_bytes()[0], mps.to_le_bytes()[1], 1, 0, 0];
    let cse1 = [7u8, 0x25, 1, 0x01, 0, 0, 0];
    // 녹음 스트리밍 (인터페이스 2): 모노 16비트 — 쓰지 않음
    let as2_0 = iface(2, 0, 0, 2, 0);
    let as2_1 = iface(2, 1, 1, 2, 0);
    let gen2 = [7u8, 0x24, 1, 6, 1, 0x01, 0x00];
    let mut fmt2 = vec![8 + 3 * rates.len() as u8, 0x24, 2, 1, 1, 2, 16, rates.len() as u8];
    for &r in rates {
        fmt2.extend_from_slice(&r.to_le_bytes()[..3]);
    }
    let ep2 = [9u8, 5, 0x82, 0x05, 0x60, 0x00, 1, 0, 0];
    let cse2 = [7u8, 0x25, 1, 0x01, 0, 0, 0];
    let hid_if = [9u8, 4, 3, 0, 1, 3, 0, 0, 0];
    let hid = [9u8, 0x21, 0x11, 1, 0, 1, 0x22, 52, 0];
    let hid_ep = [7u8, 5, 0x83, 3, 4, 0, 16];
    let mut parts: Vec<&[u8]> = vec![&ac, &hdr, &it_play, &fu_play, &ot_phones, &it_mic, &fu_mic, &ot_usb, &as1_0, &as1_1, &gen1, &fmt1, &ep1, &cse1, &as2_0, &as2_1, &gen2, &fmt2, &ep2, &cse2];
    if with_hid {
        parts.extend_from_slice(&[&hid_if, &hid, &hid_ep]);
    }
    config(&parts)
}

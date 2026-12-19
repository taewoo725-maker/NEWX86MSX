// made in Kim.T.W. 수정일 : 2026-12-19
//! 하드웨어 접근을 가린 작은 손잡이와, 기종 블록들이 같이 쓰는 순서 (이 파일은 블록마다 같은 내용으로 얼려 있다 — 고칠 일은 _v2 로).
//! 실기에서는 [`crate::abi::HostHw`] (호스트 표의 포트 칸), 시험에서는 기록하는 가짜가 이것을 채운다.

use drvabi::board::OffInfo;

/// 블록이 호스트에게 허락받은 일
pub trait Hw {
    fn inb(&mut self, port: u16) -> u8;
    fn inw(&mut self, port: u16) -> u16;
    fn outb(&mut self, port: u16, v: u8);
    fn outw(&mut self, port: u16, v: u16);
    fn ms(&mut self) -> u32;
    fn delay_us(&mut self, us: u32);
    fn log(&mut self, a: core::fmt::Arguments<'_>);
}

/// 밀리초 기다림 (호스트가 한 번에 받는 한도를 넘지 않게 나눠서)
pub fn delay_ms(h: &mut dyn Hw, ms: u32) {
    let mut left = ms;
    while left > 0 {
        let c = left.min(500);
        h.delay_us(c * 1000);
        left -= c;
    }
}

/// 직접 끄는 순서: ACPI 켜기 → 깨우기 신호(PM1·GPE) 끄고 지우기 → SLP_TYP|SLP_EN → `wait_ms` 기다림.
/// (0.5.8 = `5f13b9ba` 의 `uefi::acpi_off` 와 같은 순서. 모든 반복에 한도가 있다.)
pub fn off_sequence(h: &mut dyn Hw, a: &OffInfo) {
    if h.inw(a.cnt[0]) & 1 == 0 && a.smi != 0 && a.enable != 0 {
        h.outb(a.smi, a.enable);
        for _ in 0..300 {
            if h.inw(a.cnt[0]) & 1 != 0 {
                break;
            }
            h.delay_us(10_000);
        }
    }
    // 켜져 있는 깨우기 신호가 있으면 꺼지자마자 다시 켜진다
    for &e in a.evt.iter().filter(|&&p| p != 0 && a.evt_len >= 4) {
        h.outw(e.wrapping_add(u16::from(a.evt_len / 2)), 0);
        h.outw(e, 0xFFFF);
    }
    for (&g, &n) in a.gpe.iter().zip(&a.gpe_len).filter(|&(&g, &n)| g != 0 && n >= 2) {
        for i in 0..u16::from(n / 2) {
            h.outb(g.wrapping_add(u16::from(n / 2)).wrapping_add(i), 0);
            h.outb(g.wrapping_add(i), 0xFF);
        }
    }
    for (&c, typ) in a.cnt.iter().zip(a.slp).filter(|&(&c, _)| c != 0) {
        let v = (h.inw(c) & !(7 << 10) & !(1 << 13)) | (u16::from(typ & 7) << 10);
        h.outw(c, v);
        h.outw(c, v | (1 << 13));
    }
    delay_ms(h, a.wait_ms.min(10_000));
}

/// 앞쪽이 같은가 (대소문자 무시)
pub fn starts_ci(s: &[u8], pre: &[u8]) -> bool {
    s.len() >= pre.len() && s[..pre.len()].eq_ignore_ascii_case(pre)
}

/// 안에 들어 있나 (대소문자 무시)
pub fn contains_ci(s: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && s.windows(needle.len()).any(|w| w.eq_ignore_ascii_case(needle))
}

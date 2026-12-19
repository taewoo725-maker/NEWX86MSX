// made in Kim.T.W. 수정일 : 2026-12-19
//! Lenovo IdeaPad 310-15IKB (80TV) 고유 부분: 이 PC 인지 가리기, 직접 끄기, EC 무선 스위치 켜기.
//!
//! 바탕: `wifi/src/ath10k.rs` 의 `ec_wifi_on` (리눅스 `ideapad_laptop`: EC RAM VCMD=0x00, VDAT=0x01, 읽기 0x23·0x14, 쓰기 0x24·0x15, OSTY 0xA3) 와
//! `uefi::direct_off_machine` (17AA). 이 노트북은 BIOS 기본이 무선 꺼짐이라 EC 가 켜 주기 전에는 스캔이 채널을 못 돈다 (QCA9377, 하위 번호 17AA:0901).
//! 실기: 옛 2번 IdeaPad(QCA9377)에서 쓰던 순서 그대로. 지금 목록에서는 뺀 PC 라 **이 블록은 실기 재확인이 필요하다**.
//! ACPI EC 포트: 명령 0x66 / 데이터 0x62. 모든 기다림에 한도가 있다 (한 번 부르는 데 3 초 안).

use core::sync::atomic::{AtomicBool, Ordering};

use drvabi::board::*;

use crate::hw::{Hw, delay_ms, off_sequence, starts_ci};

pub const NAME: &str = "Lenovo IdeaPad 310-15IKB (80TV)";
pub const VERSION: u32 = 1;

/// `probe` 가 이 PC 라고 답했다 → 무선 스위치를 건드려도 된다
static ARMED: AtomicBool = AtomicBool::new(false);

/// SMBIOS 제조사 LENOVO 이고 제품 이름 "80TV…" 인 PC
pub fn probe(f: &BoardFacts) -> Option<BoardPlan> {
    if !(starts_ci(cstr(&f.smbios_vendor), b"LENOVO") && starts_ci(cstr(&f.smbios_product), b"80TV")) {
        return None;
    }
    ARMED.store(true, Ordering::Relaxed);
    Some(BoardPlan { flags: PLAN_WIFI_SWITCH, off_mode: OFF_DIRECT_CLEAR, off_wait_ms: 2000, ..BoardPlan::EMPTY })
}

/// 끝내기: 직접 끄기 순서 (전원 레지스터를 모르면 아무것도 안 하고 내장 순서로 돌려보낸다)
pub fn power_off(h: &mut dyn Hw, i: &OffInfo) -> i32 {
    if i.cnt[0] == 0 {
        return OFF_NOT_MINE;
    }
    h.log(format_args!("BOARD LENOVO_IDEAPAD: direct off"));
    off_sequence(h, i);
    OFF_DONE
}

/// 열 막기는 코어 기본
pub fn thermal(_t: &ThermIn, _budget_us: u32) -> Option<u32> {
    None
}

// ---------------------------------------------------------------- EC (ACPI EC 포트 0x62·0x66)
const EC_CMD: u16 = 0x66;
const EC_DATA: u16 = 0x62;

fn ec_wait(h: &mut dyn Hw, obf: bool) -> bool {
    for _ in 0..200_000u32 {
        let st = h.inb(EC_CMD);
        if if obf { st & 1 != 0 } else { st & 2 == 0 } {
            return true;
        }
        h.delay_us(1);
    }
    false
}

fn ec_rd(h: &mut dyn Hw, a: u8) -> Option<u8> {
    if !ec_wait(h, false) {
        return None;
    }
    h.outb(EC_CMD, 0x80);
    if !ec_wait(h, false) {
        return None;
    }
    h.outb(EC_DATA, a);
    if !ec_wait(h, true) {
        return None;
    }
    Some(h.inb(EC_DATA))
}

fn ec_wr(h: &mut dyn Hw, a: u8, v: u8) -> bool {
    if !ec_wait(h, false) {
        return false;
    }
    h.outb(EC_CMD, 0x81);
    if !ec_wait(h, false) {
        return false;
    }
    h.outb(EC_DATA, a);
    if !ec_wait(h, false) {
        return false;
    }
    h.outb(EC_DATA, v);
    ec_wait(h, false)
}

/// EC 가 VCMD 를 0 으로 지울 때까지 (최대 500 ms)
fn vpc_done(h: &mut dyn Hw) -> bool {
    let t0 = h.ms();
    while h.ms().wrapping_sub(t0) < 500 {
        match ec_rd(h, 0x00) {
            None => return false,
            Some(0) => return true,
            _ => h.delay_us(200),
        }
    }
    false
}

fn vpc_read(h: &mut dyn Hw, cmd: u8) -> Option<u8> {
    if !ec_wr(h, 0x00, cmd) || !vpc_done(h) {
        return None;
    }
    ec_rd(h, 0x01)
}

/// 데이터 먼저, 명령 나중 (리눅스 `write_ec_cmd` 와 같은 순서)
fn vpc_write(h: &mut dyn Hw, cmd: u8, data: u8) -> bool {
    ec_wr(h, 0x01, data) && ec_wr(h, 0x00, cmd) && vpc_done(h)
}

/// 반대 순서: 데이터 먼저 순서가 안 먹을 때만
fn vpc_write_alt(h: &mut dyn Hw, cmd: u8, data: u8) -> bool {
    ec_wr(h, 0x00, cmd) && ec_wr(h, 0x01, data) && vpc_done(h)
}

fn state(h: &mut dyn Hw) -> (Option<u8>, Option<u8>) {
    (vpc_read(h, 0x23), vpc_read(h, 0x14))
}

/// 리눅스 `ideapad_laptop`: EC RAM 0xA3 의 OSTY 를 6(Windows 2015)으로, W_RF(0x24)=1 (무선 전체 켜기) 뒤 rfkill 해제 W_WIFI(0x15)=1
fn wifi_on(h: &mut dyn Hw) -> i32 {
    if let Some(v) = ec_rd(h, 0xA3)
        && v & 7 != 6
    {
        let _ = ec_wr(h, 0xA3, (v & !7) | 6);
        delay_ms(h, 50);
    }
    let (rf, wf) = state(h);
    if rf != Some(1) && !vpc_write(h, 0x24, 1) {
        let _ = vpc_write_alt(h, 0x24, 1);
    }
    if wf != Some(1) && !vpc_write(h, 0x15, 1) {
        let _ = vpc_write_alt(h, 0x15, 1);
    }
    delay_ms(h, 300);
    let (a, b) = state(h);
    h.log(format_args!("BOARD LENOVO_IDEAPAD: ec wifi_on rf={a:?} wifi={b:?}"));
    i32::from(a == Some(1) && b == Some(1))
}

/// 무선 스위치: `WIFI_SW_READ` = 켜져 있으면 1·꺼짐 0·EC 가 대답 안 하면 -3, `WIFI_SW_ON` = 켜고 확인해 1·못 켬 0
pub fn wifi_switch(h: &mut dyn Hw, op: u32) -> i32 {
    if !ARMED.load(Ordering::Relaxed) {
        return -1;
    }
    match op {
        WIFI_SW_READ => match state(h) {
            (Some(1), Some(1)) => 1,
            (Some(_), Some(_)) => 0,
            _ => -3,
        },
        WIFI_SW_ON => wifi_on(h),
        _ => -1,
    }
}

// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 블록 E1000E_v1 — Intel 82574/82583 e1000e (PCIe LAN) 유선랜 드라이버를 **얼린** 판.
//!
//! 칩을 만지는 부분(`e1000`·`chips`·`desc`)은 `rust/crates/nic-pci/src/` 의 같은 이름 파일을 그대로 옮긴 것이다
//! (바꾼 것: 맨 첫 줄 날짜·`dnote!`/`dstage!` 기록 줄을 안 만듦·`rtl.rs 는 앞의 Why·InitError·Failed 정의만 남김`). 칩에 보내는 레지스터·DMA 서술자 순서는 같다.
//! `lib.rs` 의 `Hw`·`Mem`·통계 칸도 nic-pci 와 같고, [`abi`] 가 X86MSX 와의 약속(`drvabi::lan::LanApi`)을 맞춘다.
//!
//! 이 블록은 고치지 않는다. 고칠 일이 생기면 `e1000e_v2` 를 새로 만들어 `_v1` 옆에 둔다 (다른 칩 블록은 그대로).
#![no_std]
#![deny(unsafe_code)]

#[cfg(test)]
extern crate std;

use core::sync::atomic::{AtomicU32, Ordering};

// 단계 기록: 이 블록은 기록 줄을 만들지 않는다(인자도 계산하지 않음) — nic-pci 제품판과 같은 모양
macro_rules! dnote {
    ($($a:tt)*) => {
        if false {
            let _ = format_args!($($a)*);
        }
    };
}
macro_rules! dstage {
    ($($a:tt)*) => {
        if false {
            let _ = format_args!($($a)*);
        }
    };
}

#[allow(unsafe_code)]
pub mod abi;
pub mod chips;
pub mod desc;
pub mod e1000;
pub mod rtl;

#[cfg(test)]
#[allow(unsafe_code)]
mod tests;

/// 칩 레지스터(MMIO) — 읽기·쓰기는 volatile 이어야 하고 펌웨어를 부르지 않는다. 지연·시계도 여기서 준다(시험에서는 가짜 시계).
pub trait Hw {
    fn r8(&self, off: usize) -> u8;
    fn r16(&self, off: usize) -> u16;
    fn r32(&self, off: usize) -> u32;
    fn w8(&self, off: usize, v: u8);
    fn w16(&self, off: usize, v: u16);
    fn w32(&self, off: usize, v: u32);
    /// 대략 `us` 마이크로초 기다린다(바쁜 기다림)
    fn delay_us(&self, us: u32);
    /// 지금까지의 시간(µs)
    fn now_us(&self) -> u64;
}

/// 칩과 CPU 가 같이 쓰는 DMA 메모리(서술자 링 + 프레임 버퍼). 칩이 보는 주소는 [`Mem::dev_base`] 부터 연속이다.
/// 읽기·쓰기는 volatile(칩이 바꾸는 메모리).
pub trait Mem {
    /// 칩이 보는 시작 주소(256 바이트 정렬)
    fn dev_base(&self) -> u64;
    /// 크기(바이트)
    fn size(&self) -> usize;
    fn r32(&self, off: usize) -> u32;
    fn w32(&self, off: usize, v: u32);
    /// `off` 부터 `out.len()` 바이트를 읽는다
    fn read(&self, off: usize, out: &mut [u8]);
    /// `off` 부터 바이트를 쓴다
    fn write(&self, off: usize, data: &[u8]);
}

// ---------------------------------------------------------------- 공개 통계 (IO 코어가 올리고 메인이 읽는다)
static S_RX_OK: AtomicU32 = AtomicU32::new(0);
static S_TX_OK: AtomicU32 = AtomicU32::new(0);
static S_RX_BAD: AtomicU32 = AtomicU32::new(0);
static S_TX_FULL: AtomicU32 = AtomicU32::new(0);
static S_RESETS: AtomicU32 = AtomicU32::new(0);
static S_LINK_CHG: AtomicU32 = AtomicU32::new(0);
static S_LINK: AtomicU32 = AtomicU32::new(0);
static S_LAST_ISR: AtomicU32 = AtomicU32::new(0);
static S_WHY: AtomicU32 = AtomicU32::new(0);
static S_FIRST: AtomicU32 = AtomicU32::new(0);

/// 드라이버가 올린 통계 한 벌(메인 코어가 진단 줄로 보여 준다). 값은 시작한 뒤 누적.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Snapshot {
    pub rx_ok: u32,
    pub tx_ok: u32,
    pub rx_bad: u32,
    pub tx_full: u32,
    /// 복구(재초기화) 횟수
    pub resets: u32,
    pub link_changes: u32,
    /// 지금 링크: 0 = 끊김, 아니면 속도(Mbps)
    pub link_mbps: u32,
    pub link_full: bool,
    /// 마지막으로 본 인터럽트 상태 레지스터 값
    pub last_isr: u32,
    /// 마지막 복구 이유 ([`rtl::Why`] 의 수, 0 = 없음)
    pub last_reset_why: u32,
    /// 처음으로 일이 일어난 단계 깃발: 1 = 링크 올라옴, 2 = 첫 송신 완료, 4 = 첫 수신
    pub first: u32,
}

/// 통계를 읽는다(어느 코어에서나).
pub fn snapshot() -> Snapshot {
    let l = S_LINK.load(Ordering::Relaxed);
    Snapshot {
        rx_ok: S_RX_OK.load(Ordering::Relaxed),
        tx_ok: S_TX_OK.load(Ordering::Relaxed),
        rx_bad: S_RX_BAD.load(Ordering::Relaxed),
        tx_full: S_TX_FULL.load(Ordering::Relaxed),
        resets: S_RESETS.load(Ordering::Relaxed),
        link_changes: S_LINK_CHG.load(Ordering::Relaxed),
        link_mbps: l >> 1,
        link_full: l & 1 != 0,
        last_isr: S_LAST_ISR.load(Ordering::Relaxed),
        last_reset_why: S_WHY.load(Ordering::Relaxed),
        first: S_FIRST.load(Ordering::Relaxed),
    }
}

/// 드라이버가 내부 통계를 공개 칸에 올린다.
pub(crate) fn publish(s: &Snapshot) {
    S_RX_OK.store(s.rx_ok, Ordering::Relaxed);
    S_TX_OK.store(s.tx_ok, Ordering::Relaxed);
    S_RX_BAD.store(s.rx_bad, Ordering::Relaxed);
    S_TX_FULL.store(s.tx_full, Ordering::Relaxed);
    S_RESETS.store(s.resets, Ordering::Relaxed);
    S_LINK_CHG.store(s.link_changes, Ordering::Relaxed);
    S_LINK.store((s.link_mbps << 1) | u32::from(s.link_full), Ordering::Relaxed);
    S_LAST_ISR.store(s.last_isr, Ordering::Relaxed);
    S_WHY.store(s.last_reset_why, Ordering::Relaxed);
    S_FIRST.store(s.first, Ordering::Relaxed);
}

/// 통계 공개 칸을 0 으로(새 드라이버를 시작할 때)
pub(crate) fn publish_reset() {
    publish(&Snapshot::default());
}

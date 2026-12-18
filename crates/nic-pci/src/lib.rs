// made in Kim.T.W. 수정일 : 2026-12-19
//! PCI 유선랜 드라이버 (3차 W3) — Realtek RTL8168/8111 계열과 RTL8125.
//!
//! 폴링 방식(인터럽트 안 씀): 송수신 서술자 링을 MMIO 레지스터로 칩에 알리고, 수신은 소유 비트를 살펴서 가져온다. 펌웨어를 부르지 않으므로
//! 예약 코어(IO 코어)에서 돌 수 있다. 칩 레지스터(`Hw`)와 DMA 메모리(`Mem`)는 트레이트로 가려 두어 순수 논리를 호스트에서 가짜 칩으로 시험한다
//! (`tests.rs`). UEFI 쪽 붙임(펌웨어 드라이버 떼기·BAR·버스 마스터·`AllocateBuffer`+`Map`)은 [`uefi`] 에 있다.
//!
//! 구성: [`chips`] = 장치 번호·판(XID) 표·링크 해석, [`desc`] = 서술자·링 배치·수신 판정, [`rtl`] = 드라이버(Realtek 8168 계열·8125),
//! [`e1000`] = Intel e1000(8254x)·e1000e(82574) 드라이버, [`virtio`] = virtio-net(QEMU·KVM, 모던 전송) 드라이버. 뒤의 둘은 QEMU 에서 구동 시험할 수 있다.
//! 정리: `docs\PCI유선랜_RTL8168_20261128.md`, `docs\PCI유선랜_virtio_e1000e_20261128.md`.
#![no_std]

use core::sync::atomic::{AtomicU32, Ordering};

// 호스트 기본 빌드에서는 hal 을 쓰지 않는다(UEFI 붙임·시험판 기록만 씀) — 의존성 경고를 막는다
#[cfg(not(target_os = "uefi"))]
use hal as _;

// ---------------------------------------------------------------- 단계 기록 (시험판 전용)
// 초기화 단계와 레지스터 값을 위쪽(껍데기의 부팅 기록)으로 흘려 보낸다. 제품판(feature `diag` 없음)에서는 `dnote!`·`dstage!` 가 펼쳐지지 않아
// (인자 식도 계산하지 않음) 기록 문자열이 EFI 에 들어가지 않는다. 메인 코어(`diag_begin` 을 부른 코어)에서만 보낸다.

/// 기록 받는 함수: `stage`=true 면 새 단계, 아니면 단계 안의 한 줄.
pub type DiagSink = fn(stage: bool, line: &str);

/// 제품판: 단계 기록이 없다(등록해도 아무것도 안 함)
#[inline(always)]
pub fn set_diag_sink(_f: DiagSink) {}

#[inline(always)]
pub fn diag_begin() {}

// 제품판: 인자를 타입 검사만 하고(쓰지 않는 변수 경고가 안 나게) 계산하지 않는다 — `if false` 가지는 컴파일러가 지운다.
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

pub mod block;
pub mod chips;
pub mod desc;
pub mod e1000;
pub mod rtl;
#[cfg(target_os = "uefi")]
pub mod uefi;
pub mod virtio;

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

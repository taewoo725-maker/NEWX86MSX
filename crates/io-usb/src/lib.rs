// made in Kim.T.W. 수정일 : 2026-12-19
//! IO1 (`docs\IO1_USB저장장치_설계안.md`) — 자체 xHCI + USB 대용량 저장(BOT) 드라이버.
//!
//! 지금(IO1-1·IO1-2 시험 단계)은 메인 코어에서 시험 프로그램이 부른다. 레지스터(MMIO)·DMA 버퍼 읽기쓰기는 펌웨어를
//! 부르지 않으므로, 나중에 예약 코어가 그대로 전담할 수 있다(준비·해제만 펌웨어 = 메인 코어).
//! 계산 부분(TRB·링·문맥·BOT·SCSI)은 `usb-host`, 하드웨어 접근은 `hal`.
#![no_std]

#[cfg(target_os = "uefi")]
pub mod blk;
pub mod hub3;
pub mod audioblk;
#[cfg(target_os = "uefi")]
pub mod xhci;


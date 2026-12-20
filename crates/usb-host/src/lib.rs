// made in Kim.T.W. 수정일 : 2026-12-19
//! IO1 (`docs\IO1_USB저장장치_설계안.md`) — USB 호스트 쪽 **계산 부분**: 하드웨어를 만지지 않는다.
//!
//! - [`trb`]: xHCI 의 일 단위(TRB, 16바이트)와 종류·만들기
//! - [`ring`]: 우리가 채우는 링(명령 링·전송 링)과 컨트롤러가 채우는 이벤트 링(사이클 비트 규약)
//! - [`bot`]: USB 대용량 저장 Bulk-Only Transport — 명령 꾸러미(CBW)·상태(CSW)
//! - [`scsi`]: 저장장치에 보내는 SCSI 명령과 응답 해석
//!
//! 레지스터 읽기/쓰기·DMA 메모리·캐시 순서(쓰기 장벽)는 HAL 이 맡는다. 여기서는 링을 **보통 메모리 조각**으로
//! 다루므로 PC 에서 시험할 수 있다. `unsafe` 없음.
#![no_std]
#![forbid(unsafe_code)]

pub mod asix;
pub mod bot;
pub mod cdc_ecm;
pub mod ctx;
pub mod desc;
pub mod devpath;
pub mod hid;
pub mod hidmouse;
pub mod hidpad;
pub mod hotplug;
pub mod hub;
pub mod isoch;
pub mod midi;
pub mod padmap;
pub mod r8152;
pub mod ring;
pub mod scsi;
pub mod trb;
pub mod uac;
pub mod usbwifi;
pub mod uvc;
pub mod xhci_logic;

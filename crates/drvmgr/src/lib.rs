// made in Kim.T.W. 수정일 : 2026-12-19
//! 드라이버 관리자 — X86MSX 가 USB 의 드라이버 블록(`DRV\<종류>\<블록>\`)을 찾아 지키며 올린다 (레고 원칙: 되는 블록은 건드리지 않고, 새 것은 새 블록으로 꽂는다).
//!
//! 종류와 상관없는 공통 부분 (앞으로 소리·터치패드·유선랜 블록도 같이 쓴다):
//! - [`ini`] — `BLOCK.INI` (블록 이름·종류·PCI 번호·자료 파일·드라이버 파일마다 판·지문·보호 표시)
//! - [`sha256`] — 파일 지문. [`choose`] — 어느 파일을 쓸지 (시험 스위치·PC 기억·보호·새 판·실패 표시) + 지문 잠금
//! - [`boot`] — 부팅 때 고른 파일만 읽기. [`pe`]·[`load`] — 작은 PE 적재기와 함수 표 확인(장치 종류 포함)
//! - [`mem`] — PC 마다의 기억 `PCMEM.INI`. [`fp`] — PC 지문. [`marker`] — "시도 중" 표시·"안 되는 파일" 목록 (UEFI 변수)
//!
//! 무선랜 전용: [`wifi`] (함수 표 → `wifi::dev::WifiDev`, 지킴이).
//!
//! 호스트에서 시험한다. UEFI 쪽(메모리·변수·PCI)은 `io-boot`·`shell` 이 붙인다.
#![no_std]

pub mod boot;
pub mod choose;
pub mod fp;
pub mod ini;
pub mod load;
pub mod marker;
pub mod mem;
pub mod pe;
pub mod sha256;
pub mod wifi;
pub mod sound;
pub mod touch;
pub mod lan;
pub mod board;
pub mod usbsound;
pub mod usbwifi;

/// X86MSX 가 아는 보호 드라이버 파일의 지문 — 같은 이름의 파일은 바이트가 이 값이어야 쓴다 (BLOCK.INI 를 고쳐도 풀리지 않는 잠금).
/// 만드는 법·도구판: `tools\build_drv.ps1` (같은 소스·같은 도구판 → 같은 바이트).
pub const KNOWN: &[(&str, [u8; 32])] = &[
    // RTL8822CE_v1: c7f71f17 의 rtw 드라이버 (1번 노트북에서 12/08 부터 됨), rustc 1.100.0, 2026-12-18 — sha256 f4d2cccbce6ce77f8475a2df5e5672b419b2325fc868b926ccd02d6727c7227e
    (
        "RTL8822CE_v1.DRV",
        [0xf4, 0xd2, 0xcc, 0xcb, 0xce, 0x6c, 0xe7, 0x7f, 0x84, 0x75, 0xa2, 0xdf, 0x5e, 0x56, 0x72, 0xb4, 0x19, 0xb2, 0x32, 0x5f, 0xc8, 0x68, 0xb9, 0x26, 0xcc, 0xd0, 0x2d, 0x67, 0x27, 0xc7, 0x22, 0x7e],
    ),
];

/// 블록 폴더 안 파일의 위치: `DRV\<종류 폴더>\<블록>\<파일>` (`file` 이 비면 폴더)
pub fn block_path(out: &mut [u8], class: u32, block: &str, file: &str) -> Option<usize> {
    let c = drvabi::class_folder(class)?;
    let mut n = 0;
    let sep = if file.is_empty() { "" } else { "\\" };
    for part in ["DRV\\", c, "\\", block, sep, file] {
        let e = n + part.len();
        out.get_mut(n..e)?.copy_from_slice(part.as_bytes());
        n = e;
    }
    Some(n)
}

// made in Kim.T.W. 수정일 : 2026-12-16
//! 화면이 지금 몇 번째 줄을 그리는지 읽기 (9.0.23 `uefi/main.c` `vs_probe` 4.0.29) — 화면 맞추기(찢김 막기)용. **읽기만** 한다.
//!
//! 1. 인텔 내장 그래픽의 PIPE DSL (0x70000/71000/72000, PCI 00:02.0 BAR0)
//! 2. 엔비디아 rgpos (Fermi~Pascal 0x616340, Volta 이상 0x616330, 머리마다 0x800)
//! 3. 레거시 VGA 상태 레지스터 0x3DA / 0x3BA 비트 3 (귀선)
//!
//! 9.0.23 의 AMD 레지스터 자동 찾기(MMIO 훑기)는 옮기지 않았다 (PC 에 따라 멈춘 일이 있어 — 3 번 길만 시험한다).
//! 어느 후보가 진짜인지는 부르는 쪽이 주기를 재 보고 정한다.

use super::bus::{PciDev, pci_devices};
use crate::BspToken;
use crate::mmio::Mmio;

/// 후보 하나
#[derive(Clone, Copy)]
pub enum Source {
    /// 스캔 줄 번호 레지스터
    Line { reg: Mmio, mask: u32, what: &'static str },
    /// VGA 상태 포트 (귀선 비트)
    Vga(u16),
}

impl Source {
    pub fn name(&self) -> &'static str {
        match self {
            Source::Line { what, .. } => what,
            Source::Vga(0x3DA) => "VGA 3DA",
            Source::Vga(_) => "VGA 3BA",
        }
    }

    /// 지금 그리는 줄 번호 (VGA 는 None)
    pub fn line(&self) -> Option<u32> {
        match self {
            Source::Line { reg, mask, .. } => Some(reg.read32(0) & mask),
            Source::Vga(_) => None,
        }
    }

    /// 귀선 중인가 (VGA 만, 줄 번호 길은 false)
    pub fn retrace(&self) -> bool {
        match self {
            Source::Line { .. } => false,
            Source::Vga(port) => inb(*port) & 8 != 0,
        }
    }
}

fn inb(port: u16) -> u8 {
    let v: u8;
    // SAFETY: VGA 입력 상태 레지스터 읽기 (부작용은 속성 제어기 순서 되돌림뿐).
    unsafe { core::arch::asm!("in al, dx", out("al") v, in("dx") port, options(nomem, nostack, preserves_flags)) };
    v
}

/// 메모리 BAR0 주소 (메모리 접근이 켜진 장치만)
fn bar0(t: &BspToken, d: &PciDev) -> Option<u64> {
    let cmd = d.cfg_read32(t, 4)?;
    let lo = d.cfg_read32(t, 0x10)?;
    if cmd & 2 == 0 || lo & 1 != 0 {
        return None;
    }
    let mut base = u64::from(lo & 0xFFFF_FFF0);
    if lo & 6 == 4 {
        base |= u64::from(d.cfg_read32(t, 0x14)?) << 32;
    }
    (base != 0).then_some(base)
}

/// 시험해 볼 후보를 앞에서부터 `out` 에 채우고 개수를 돌려준다. `gpu` 에는 처음 그래픽 장치의 (제조사, 장치) 를 적는다
pub fn candidates(t: &BspToken, out: &mut [Option<Source>], gpu: &mut (u16, u16)) -> usize {
    let mut devs = [None; 64];
    let n = pci_devices(t, &mut devs);
    let mut k = 0;
    let mut push = |s: Source| {
        if let Some(slot) = out.get_mut(k) {
            *slot = Some(s);
            k += 1;
        }
    };
    for d in devs[..n].iter().flatten() {
        if d.class.0 != 0x03 {
            continue;
        }
        if gpu.0 == 0 {
            *gpu = (d.vendor, d.device);
        }
        let Some(base) = bar0(t, d) else {
            continue;
        };
        if d.vendor == 0x8086 && d.bus == 0 && d.dev == 2 && d.func == 0 {
            for (off, what) in [(0x70000, "Intel pipe A"), (0x71000, "Intel pipe B"), (0x72000, "Intel pipe C")] {
                // SAFETY: 펌웨어가 켠 그래픽 장치의 BAR0 안 레지스터(그대로 매핑됨), 읽기만.
                push(Source::Line { reg: unsafe { Mmio::new(base + off) }, mask: 0x1FFF, what });
            }
        } else if d.vendor == 0x10DE {
            for off in [0x616330u64, 0x616340] {
                for head in 0..4u64 {
                    // SAFETY: 위와 같음.
                    push(Source::Line { reg: unsafe { Mmio::new(base + off + head * 0x800) }, mask: 0xFFFF, what: "NVIDIA" });
                }
            }
        }
    }
    push(Source::Vga(0x3DA));
    push(Source::Vga(0x3BA));
    k
}

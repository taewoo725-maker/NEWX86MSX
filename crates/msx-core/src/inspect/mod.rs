// made in Kim.T.W. 수정일 : 2026-12-29
//! 들여다보기: 치트 찾기·메모리·디버거·되감기의 바탕. 화면은 껍데기(`shell::inspwin`).

pub mod cheat;
pub mod debug;
pub mod disasm;
pub mod rewind;

use crate::machine::Machine;
use crate::mem::BLOCK;
use crate::msx::Msx;

/// 본체 RAM 영역: (첫 블록, 블록 수). 매퍼 RAM 이 있으면 그 전부, 없으면 본체 64 KiB
fn ram_blocks(m: &Machine<'_, Msx<'_>>) -> (u16, usize) {
    let mp = &m.dev.sys.mapper;
    if mp.size > 0 {
        (mp.first, mp.size as usize / BLOCK)
    } else {
        (m.dev.sys.ram_first, 8)
    }
}

/// 본체 RAM 전부 (치트 찾기·메모리 창이 보는 것)
pub fn ram<'m>(m: &'m Machine<'_, Msx<'_>>) -> &'m [u8] {
    let (first, n) = ram_blocks(m);
    m.mem.region(first, n)
}

pub fn ram_mut<'m>(m: &'m mut Machine<'_, Msx<'_>>) -> &'m mut [u8] {
    let (first, n) = ram_blocks(m);
    m.mem.region_mut(first, n)
}

/// CPU 주소가 지금 RAM 이면 그 RAM 자리
pub fn ram_off(m: &Machine<'_, Msx<'_>>, addr: u16) -> Option<u32> {
    let page = usize::from(addr >> 14);
    let ps = usize::from(m.mem.primary >> (page * 2)) & 3;
    let ss = if m.mem.subslotted[ps] { usize::from(m.mem.subslot[ps] >> (page * 2)) & 3 } else { 0 };
    let b = m.mem.slot_rd[ps][ss][usize::from(addr >> 13)];
    let (first, n) = ram_blocks(m);
    let k = usize::from(b).checked_sub(usize::from(first))?;
    (k < n).then(|| (k * BLOCK + usize::from(addr) % BLOCK) as u32)
}

/// RAM 자리가 지금 보이는 CPU 주소 (안 보이면 None)
pub fn ram_addr(m: &Machine<'_, Msx<'_>>, off: u32) -> Option<u16> {
    let low = (off as usize % BLOCK) as u16;
    (0..8u16).map(|k| k * BLOCK as u16 + low).find(|&a| ram_off(m, a) == Some(off))
}

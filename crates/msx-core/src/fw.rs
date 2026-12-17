// made in Kim.T.W. 수정일 : 2026-11-29
//! 기종 내장 펌웨어 매퍼·문절 변환(Bunsetsu)·사전(Jisyo) (3.4.0 DEV-21·23·24). 정답지: 9.0.23 `src/fw.h`, `msx.c` 의
//! `fw_map`·`fw_reset`·`fw_read`·`fw_write`·`bun_read`·`bun_write`, `regions.inc` 의 `rg_fw`·`rg_bunsetsu`·`rg_jisyo`, `memdev.inc` 의 `mc_fw`·`mc_bun`.
//!
//! - `FW_PANASONIC` (blueMSX 27 SRAM 16 KB·68 32 KB·142 WX 16 KB, 139 도 같은 종류): 8 KiB 창 8개(0000h~FFFFh).
//!   6000h~7FEFh 쓰기 = 창 뱅크 아래 8비트(창 5·6 은 서로 바뀜), 7FF8h = 9번째 비트, 7FF9h = 제어.
//!   뱅크 80h~ = SRAM, 180h~ = 본체 매퍼 RAM(turbo R). 제어 비트 2·4·3 이면 7FF0h~7·7FF8h·7FF9h 읽기로 상태.
//! - `FW_NATIONAL` (31): 16 KiB 창 4개, 6400h/6000h/7000h/7400h = 창 0/1/2/3, 7FF9h 제어,
//!   제어 비트 1 이면 x3FFAh~C = SRAM 주소, x3FFDh = SRAM 자료(4 KB, 읽고 쓰면 주소 +1), 비트 2 면 7FF0h/2/4/6 읽기 = 뱅크.
//! - `FW_HALNOTE` (40, 롬 1 MB): 4000h~BFFFh 8 KiB 뱅크(x0FFFh 에 쓰기), 창 2 비트 7 = SRAM 16 KB 를 0000h~3FFFh 에,
//!   창 3 비트 7 = 7000h~7FFFh 에 2 KB 작은 뱅크 둘(77FFh·7FFFh 에 쓰기, 롬 80000h 부터).
//! - Bunsetsu(28)/Jisyo(29): 문절 변환 롬 4000h~BFFFh, BFFCh~E = 사전 주소(17비트), BFFFh 읽기 = 사전 바이트(주소 +1).
//!
//! 메모리 연결: 읽기는 슬롯 표(`MemoryMap::slot_rd`)의 8 KiB 블록 번호로 — 뱅크가 바뀌면 [`Fw::map`] 이 표를 고치고 기계가 칸을 다시 가리킨다
//! (9.0.23 `fw_map` + `update_all_pages`). 쓰기는 늘 [`Fw::write`] 가 받는다(쓰기 표는 버림 블록, Panasonic 매퍼 RAM 뱅크만 그 블록).
//! 롬·SRAM·사전은 모두 기계 메모리 영역(arena) 안 블록이라 상태 저장이 SRAM 을 그대로 담는다.

use crate::mem::{BLOCK, DISCARD_BLOCK, FF_BLOCK, MemoryMap};
use crate::msx::MapperRam;

pub const FW_NONE: u8 = 0;
pub const FW_PANASONIC: u8 = 1;
pub const FW_NATIONAL: u8 = 2;
pub const FW_HALNOTE: u8 = 3;

/// 펌웨어 장치 상태 (9.0.23 `FwDev` 중 Matsushita 를 뺀 것 — Matsushita 는 `Msx::mat_*`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Fw {
    /// `FW_*`
    pub kind: u8,
    /// 롬이 놓인 첫 메모리 블록·바이트 수
    rom_first: u16,
    rom_size: u32,
    /// 차지하는 기본·확장 슬롯 (확장 슬롯이 나뉘지 않았으면 확장은 보지 않음)
    ps: u8,
    ss: u8,
    subslotted: bool,
    /// 차지하는 8 KiB 블록
    start: u8,
    count: u8,
    bank: [u16; 8],
    ctrl: u8,
    /// Halnote 작은 뱅크
    sub: [u8; 2],
    sram_on: bool,
    sub_on: bool,
    /// National SRAM 주소
    sram_addr: u32,
    /// SRAM 이 놓인 첫 메모리 블록·바이트 수 (SRAM 은 처음 FFh)
    sram_first: u16,
    sram_size: u32,
    /// Panasonic: SRAM 을 뱅크 8개에 되풀이(WX·WSX, 종류 142)
    sram_mirror: bool,
    /// Panasonic: 180h~ = 본체 매퍼 RAM (turbo R, 종류 27·68)
    ram_banks: bool,
    /// SRAM 이 바뀜 (저장은 셸 몫 — 9.0.23 persist.c)
    pub sram_dirty: bool,
    /// 사전(Jisyo) 롬: 첫 블록·바이트 수 (0 = 없음), 주소 17비트
    jisyo_first: u16,
    jisyo_size: u32,
    jisyo_addr: u32,
    /// Bunsetsu 롬이 있는 슬롯
    bun: bool,
    bun_ps: u8,
    bun_ss: u8,
    bun_subslotted: bool,
}

impl Fw {
    /// 영역(종류 번호 `blue`) 에 맞는 SRAM 바이트 (9.0.23 `rg_fw`: 68 → 32 KB, National(31) → 4 KB, 그 밖 → 16 KB)
    pub fn sram_bytes_for(blue: i32) -> u32 {
        if blue == 68 {
            32768
        } else if blue == 31 {
            4096
        } else {
            16384
        }
    }

    /// SRAM 이 차지하는 메모리 블록 수 (한 블록 이상)
    pub fn sram_blocks_for(blue: i32) -> u16 {
        Self::sram_bytes_for(blue).div_ceil(BLOCK as u32) as u16
    }

    /// 9.0.23 `rg_fw`: 펌웨어 영역을 단다. 롬은 `rom_first` 블록부터 `rom_size` 바이트, SRAM 은 `sram_first` 블록부터. 상태는 [`Fw::reset`] 이 맞춘다.
    #[allow(clippy::too_many_arguments)]
    pub fn setup(&mut self, blue: i32, ps: u8, ss: u8, subslotted: bool, start: u8, count: u8, rom_first: u16, rom_size: u32, sram_first: u16) {
        self.kind = if blue == 31 {
            FW_NATIONAL
        } else if blue == 40 {
            FW_HALNOTE
        } else {
            FW_PANASONIC
        };
        self.rom_first = rom_first;
        self.rom_size = rom_size;
        self.ps = ps;
        self.ss = ss;
        self.subslotted = subslotted;
        self.start = start;
        self.count = count;
        self.sram_first = sram_first;
        self.sram_size = Self::sram_bytes_for(blue);
        self.sram_mirror = blue == 142;
        self.ram_banks = blue == 27 || blue == 68;
    }

    /// 슬롯 확장을 실행 중에 바꾼 뒤(9.0.23 `msx_set_expand`): 기본 슬롯마다 서브슬롯으로 나뉘었는지를 다시 맞춘다
    pub fn resubslot(&mut self, sub: [bool; 4]) {
        self.subslotted = sub[usize::from(self.ps) & 3];
        self.bun_subslotted = sub[usize::from(self.bun_ps) & 3];
    }

    /// 9.0.23 `rg_bunsetsu`: 문절 변환 롬이 있는 슬롯 (롬 자체는 슬롯 표에 깔려 있음)
    pub fn setup_bunsetsu(&mut self, ps: u8, ss: u8, subslotted: bool) {
        self.bun = true;
        self.bun_ps = ps;
        self.bun_ss = ss;
        self.bun_subslotted = subslotted;
    }

    /// 9.0.23 `rg_jisyo`: 사전 롬 (메모리 블록 `first` 부터 `size` 바이트)
    pub fn setup_jisyo(&mut self, first: u16, size: u32) {
        self.jisyo_first = first;
        self.jisyo_size = size;
    }

    /// 9.0.23 `mc_fw`: 이 칸(블록 `b`, 8 KiB)·슬롯에 펌웨어 읽기·쓰기 사슬이 있는가
    pub fn claims_fw(&self, b: usize, ps: usize, ss: usize) -> bool {
        self.kind != FW_NONE
            && ps == usize::from(self.ps)
            && (!self.subslotted || ss == usize::from(self.ss))
            && b >= usize::from(self.start)
            && b < usize::from(self.start) + usize::from(self.count)
    }

    /// 9.0.23 `mc_bun`: 블록 5(A000h~BFFFh) 에 문절 변환 사슬이 있는가
    pub fn claims_bun(&self, b: usize, ps: usize, ss: usize) -> bool {
        b == 5 && self.bun && ps == usize::from(self.bun_ps) && (!self.bun_subslotted || ss == usize::from(self.bun_ss))
    }

    fn sram_banks(&self) -> u32 {
        if self.sram_mirror { 8 } else { self.sram_size / 8192 }
    }

    /// 9.0.23 `fw_sram_off`: 뱅크 `b`(80h~) 의 SRAM 안 바이트 위치 = ((b - 80h) * 8192) % sram_size
    fn sram_off(&self, b: u32) -> u32 {
        ((b - 0x80) * 8192) % if self.sram_size != 0 { self.sram_size } else { 8192 }
    }

    /// 9.0.23 `fw_rom8`: 롬의 8 KiB 뱅크 `bank` (롬 8 KiB 블록 수로 되풀이, 롬이 8 KiB 미만이면 FFh 블록)
    fn rom8(&self, bank: u32) -> u16 {
        let nb = self.rom_size / 8192;
        if nb != 0 { self.rom_first + (bank % nb) as u16 } else { FF_BLOCK }
    }

    /// 9.0.23 `fw_map`: 슬롯 표의 이 슬롯 칸(`start..start+count`)을 뱅크대로 다시 놓는다. 부른 쪽이 칸을 다시 가리켜야 한다(`update_all_pages`).
    pub fn map(&self, mem: &mut MemoryMap<'_>, mapper: &MapperRam) {
        if self.kind == FW_NONE {
            return;
        }
        let (s, q) = (usize::from(self.ps), usize::from(self.ss));
        for r in usize::from(self.start)..(usize::from(self.start) + usize::from(self.count)).min(8) {
            match self.kind {
                FW_PANASONIC => {
                    let b = u32::from(self.bank[r]);
                    if b >= 0x80 && b - 0x80 < self.sram_banks() {
                        mem.slot_rd[s][q][r] = self.sram_first + (self.sram_off(b) / 8192) as u16;
                        mem.slot_wr[s][q][r] = DISCARD_BLOCK;
                    } else if b >= 0x180 && self.ram_banks && mapper.size != 0 {
                        // 본체 매퍼 RAM: o = ((b - 180h) * 8192) & (mram_size - 1) (넘치면 되풀이)
                        let o = ((b - 0x180) * 8192) & (mapper.size - 1);
                        let blk = mapper.first + (o / 8192) as u16;
                        mem.slot_rd[s][q][r] = blk;
                        mem.slot_wr[s][q][r] = blk;
                    } else {
                        mem.slot_rd[s][q][r] = self.rom8(b);
                        mem.slot_wr[s][q][r] = DISCARD_BLOCK;
                    }
                }
                FW_NATIONAL => {
                    // 16 KiB 창 r>>1 = 롬 16 KiB 뱅크 → 8 KiB 뱅크 b16*2 + (r & 1)
                    let b16 = u32::from(self.bank[r >> 1]);
                    mem.slot_rd[s][q][r] = self.rom8(b16 * 2 + (r as u32 & 1));
                    mem.slot_wr[s][q][r] = DISCARD_BLOCK;
                }
                FW_HALNOTE => {
                    mem.slot_rd[s][q][r] = if r < 2 {
                        if self.sram_on { self.sram_first + r as u16 } else { FF_BLOCK }
                    } else if r < 6 {
                        self.rom8(u32::from(self.bank[r]))
                    } else {
                        FF_BLOCK
                    };
                    mem.slot_wr[s][q][r] = DISCARD_BLOCK;
                }
                _ => {}
            }
        }
    }

    /// 9.0.23 `fw_reset` 중 펌웨어·사전 부분: 뱅크·제어·작은 뱅크·SRAM 켜짐·National SRAM 주소·사전 주소를 0 으로, 표를 다시 놓는다.
    /// (SRAM 내용·`sram_dirty` 는 그대로. Matsushita 부분은 `Msx::reset`.) 부른 쪽이 칸을 다시 가리켜야 한다.
    pub fn reset(&mut self, mem: &mut MemoryMap<'_>, mapper: &MapperRam) {
        self.bank = [0; 8];
        self.ctrl = 0;
        self.sub = [0; 2];
        self.sram_on = false;
        self.sub_on = false;
        self.sram_addr = 0;
        self.jisyo_addr = 0;
        self.map(mem, mapper);
    }

    fn sram_get(&self, mem: &MemoryMap<'_>, i: u32) -> u8 {
        mem.block(self.sram_first + (i / 8192) as u16)[(i % 8192) as usize]
    }

    fn sram_set(&mut self, mem: &mut MemoryMap<'_>, i: u32, v: u8) {
        mem.block_mut(self.sram_first + (i / 8192) as u16)[(i % 8192) as usize] = v;
        self.sram_dirty = true;
    }

    /// SRAM 전체(저장용, `sram_size` 바이트). 처음 FFh. 이 장치가 없으면 빈 조각.
    pub fn sram<'m>(&self, mem: &'m MemoryMap<'_>) -> &'m [u8] {
        if self.kind == FW_NONE {
            return &[];
        }
        // 블록은 이어져 있으므로 첫 블록부터 필요한 만큼
        let n = (self.sram_size as usize).div_ceil(BLOCK);
        &mem.region(self.sram_first, n)[..self.sram_size as usize]
    }

    /// SRAM 을 고친다(불러오기용). 저장 파일에서 읽어 넣을 때 `sram_dirty` 는 건드리지 않는다.
    pub fn sram_mut<'m>(&self, mem: &'m mut MemoryMap<'_>) -> &'m mut [u8] {
        if self.kind == FW_NONE {
            return &mut [];
        }
        let n = (self.sram_size as usize).div_ceil(BLOCK);
        &mut mem.region_mut(self.sram_first, n)[..self.sram_size as usize]
    }

    /// 9.0.23 `fw_read`: 특별한 읽기면 값, 아니면 `None`(보통 메모리 — 슬롯 표대로)
    pub fn read(&mut self, mem: &MemoryMap<'_>, a: u16) -> Option<u8> {
        match self.kind {
            FW_PANASONIC => {
                if self.ctrl & 0x04 != 0 && (0x7FF0..0x7FF8).contains(&a) {
                    return Some(self.bank[usize::from(a & 7)] as u8);
                }
                if self.ctrl & 0x10 != 0 && a == 0x7FF8 {
                    // 창 7..0 의 9번째 비트를 위에서부터 모음 (비트 i = 창 i)
                    let mut v = 0u8;
                    for i in (0..8).rev() {
                        v = (v << 1) | ((self.bank[i] >> 8) & 1) as u8;
                    }
                    return Some(v);
                }
                if self.ctrl & 0x08 != 0 && a == 0x7FF9 {
                    return Some(self.ctrl);
                }
            }
            FW_NATIONAL => {
                if self.ctrl & 0x04 != 0 && (a & 0x7FF9) == 0x7FF0 {
                    return Some(self.bank[usize::from((a & 6) >> 1)] as u8);
                }
                if self.ctrl & 0x02 != 0 && (a & 0x3FFF) == 0x3FFD {
                    let v = self.sram_get(mem, self.sram_addr & 0x0FFF);
                    self.sram_addr = self.sram_addr.wrapping_add(1);
                    return Some(v);
                }
            }
            FW_HALNOTE if self.sub_on && (0x7000..0x8000).contains(&a) => {
                // 롬 80000h 부터 2 KB 작은 뱅크 둘 (7000h~77FFh = sub[0], 7800h~7FFFh = sub[1])
                let o = 0x80000u32 + u32::from(self.sub[usize::from(a >= 0x7800)]) * 0x800 + u32::from(a & 0x7FF);
                return Some(if o < self.rom_size { mem.block(self.rom_first + (o / 8192) as u16)[(o % 8192) as usize] } else { 0xFF });
            }
            _ => {}
        }
        None
    }

    /// 9.0.23 `fw_write` (늘 "처리함"). 뱅크가 바뀌어 슬롯 표를 고쳤으면 true — 부른 쪽이 칸을 다시 가리켜야 한다.
    pub fn write(&mut self, mem: &mut MemoryMap<'_>, mapper: &MapperRam, a: u16, v: u8) -> bool {
        let r = usize::from(a >> 13);
        match self.kind {
            FW_PANASONIC => {
                if (0x6000..0x7FF0).contains(&a) {
                    let mut g = usize::from((a & 0x1C00) >> 10);
                    if g == 5 || g == 6 {
                        g ^= 3;
                    }
                    self.bank[g] = (self.bank[g] & 0x100) | u16::from(v);
                    self.map(mem, mapper);
                    return true;
                } else if a == 0x7FF8 {
                    let mut v = v;
                    for bk in &mut self.bank {
                        *bk = (*bk & 0xFF) | (u16::from(v & 1) << 8);
                        v >>= 1;
                    }
                    self.map(mem, mapper);
                    return true;
                } else if a == 0x7FF9 {
                    self.ctrl = v;
                } else {
                    let b = u32::from(self.bank[r]);
                    if b >= 0x80 && b - 0x80 < self.sram_banks() {
                        let i = self.sram_off(b) + u32::from(a & 0x1FFF);
                        self.sram_set(mem, i, v);
                    } else if b >= 0x180 && self.ram_banks && mapper.size != 0 {
                        let o = ((b - 0x180) * 8192) & (mapper.size - 1);
                        mem.block_mut(mapper.first + (o / 8192) as u16)[usize::from(a & 0x1FFF)] = v;
                    }
                }
            }
            FW_NATIONAL => {
                let bank = match a {
                    0x6000 => Some(1),
                    0x6400 => Some(0),
                    0x7000 => Some(2),
                    0x7400 => Some(3),
                    _ => None,
                };
                if let Some(g) = bank {
                    self.bank[g] = u16::from(v);
                    self.map(mem, mapper);
                    return true;
                } else if a == 0x7FF9 {
                    self.ctrl = v;
                } else if self.ctrl & 0x02 != 0 {
                    let x = a & 0x3FFF;
                    if x == 0x3FFA {
                        self.sram_addr = (self.sram_addr & 0x00FFFF) | u32::from(v) << 16;
                    } else if x == 0x3FFB {
                        self.sram_addr = (self.sram_addr & 0xFF00FF) | u32::from(v) << 8;
                    } else if x == 0x3FFC {
                        self.sram_addr = (self.sram_addr & 0xFFFF00) | u32::from(v);
                    } else if x == 0x3FFD {
                        self.sram_set(mem, self.sram_addr & 0x0FFF, v);
                        self.sram_addr = self.sram_addr.wrapping_add(1);
                    }
                }
            }
            FW_HALNOTE => {
                if a < 0x4000 {
                    if self.sram_on {
                        self.sram_set(mem, u32::from(a), v);
                    }
                } else if a < 0xC000 {
                    if a == 0x77FF || a == 0x7FFF {
                        self.sub[usize::from(a >= 0x7800)] = v;
                    } else if a & 0x1FFF == 0x0FFF {
                        self.bank[r] = u16::from(v);
                        if r == 2 {
                            self.sram_on = v & 0x80 != 0;
                        }
                        if r == 3 {
                            self.sub_on = v & 0x80 != 0;
                        }
                        self.map(mem, mapper);
                        return true;
                    }
                }
            }
            _ => {}
        }
        false
    }

    /// 9.0.23 `bun_read`: BFFFh 읽기 = 사전 바이트(`jisyo[addr % size]`), 주소 +1 (17비트). 사전이 없거나 다른 주소면 `None`.
    pub fn bun_read(&mut self, mem: &MemoryMap<'_>, a: u16) -> Option<u8> {
        if a != 0xBFFF || self.jisyo_size == 0 {
            return None;
        }
        let o = self.jisyo_addr % self.jisyo_size;
        let v = mem.block(self.jisyo_first + (o / 8192) as u16)[(o % 8192) as usize];
        self.jisyo_addr = (self.jisyo_addr + 1) & 0x1FFFF;
        Some(v)
    }

    /// 9.0.23 `bun_write`: BFFCh = 주소 아래 8비트, BFFDh = 가운데 8비트, BFFEh 비트 0 = 위 1비트
    pub fn bun_write(&mut self, a: u16, v: u8) {
        match a {
            0xBFFC => self.jisyo_addr = (self.jisyo_addr & 0x1FF00) | u32::from(v),
            0xBFFD => self.jisyo_addr = (self.jisyo_addr & 0x100FF) | u32::from(v) << 8,
            0xBFFE => self.jisyo_addr = (self.jisyo_addr & 0x0FFFF) | u32::from(v & 1) << 16,
            _ => {}
        }
    }
}

impl crate::state::Field for Fw {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; kind, rom_first, rom_size, ps, ss, subslotted, start, count, bank, ctrl, sub, sram_on, sub_on, sram_addr,
            sram_first, sram_size, sram_mirror, ram_banks, sram_dirty, jisyo_first, jisyo_size, jisyo_addr, bun, bun_ps, bun_ss, bun_subslotted);
        v.leave();
    }
}

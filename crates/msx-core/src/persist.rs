// made in Kim.T.W. 수정일 : 2026-12-05
//! 영속 데이터 선언 — 꺼도 남는 메모리(배터리 SRAM·플래시·펌웨어 SRAM)를 USB 의 `SRAM\` 폴더에 어떤 꼴·이름으로 남길지
//! (9.0.23 `src/persist.c`·`persist.h` + `kernel/fe_state.inc` 의 `sram_path`·`sram_load`·`sram_save`·`flash_file_*`·`fw_sram_*`).
//!
//! 이 모듈은 순수 계산이다 (파일 읽기·쓰기와 시점은 셸 몫 — 바뀐 뒤 2초·끝낼 때). 사용자의 예전 저장 파일이 그대로 읽히도록
//! **파일 이름과 바이트 꼴은 9.0.23 과 같다**:
//! - FM-PAC·PAC: `FMPAC.pac`·`PAC.pac` (내장 자리는 `_builtin`) = "PAC2 BACKUP DATA" 머리 16바이트 + 8190바이트 (머리 없는 8192바이트 옛 파일도 읽음)
//! - ASCII8/16 SRAM·Game Master 2: 롬 파일 이름(확장자 뺌)`.sram` — 8 KiB (ASCII8 SRAM 32 KB 는 32 KiB), 롬 파일로 넣었을 때만
//! - ASCII16-X·Yamanooto·Flash-ROM SCC: 롬 이름`.flash` (또는 빈 카트리지 고정 이름) — 바뀐 8 KiB 조각만 "XFL1", 조각이 127 개 넘으면 칩 전체
//! - HBI-55: `HBI-55.sram` 4096, FS-CA1: `FS-CA1.sram` 8192
//! - Ese-RAM·Ese-SCC·MEGA-SCSI·WAVE-SCSI·MFR SCC(+): 카트리지 메모리 전체 (`EseRAM_512KB.sram` 꼴 등)
//! - 기종 펌웨어 SRAM + Matsushita 2 KiB: `<기종 이름>.fwsram`

use crate::cart::{Cart, Mapper};
use crate::machine::Machine;
use crate::msx::{IoObserver, Msx};

/// 저장 꼴 (9.0.23 `PersistFmt`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    /// 메모리 그대로. 읽을 때 파일이 짧으면 앞부분만
    Raw,
    /// "PAC2 BACKUP DATA" 머리 16바이트 + 8190바이트 (FM-PAC·PAC). 머리가 없으면 그대로 읽음
    Pac,
    /// 바뀐 8 KiB 조각만 ("XFL1"), 많으면 칩 전체
    Flash,
}

/// 파일 이름 글 (고정 이름 또는 롬 이름 뒤에 붙는 꼬리 — 최대 47 바이트)
#[derive(Clone, Copy)]
pub struct Name {
    b: [u8; 48],
    n: usize,
}

impl Name {
    fn new(s: &str) -> Self {
        let mut r = Self { b: [0; 48], n: 0 };
        r.push(s);
        r
    }
    fn push(&mut self, s: &str) {
        for &c in s.as_bytes() {
            if self.n < 47 {
                self.b[self.n] = c;
                self.n += 1;
            }
        }
    }
    fn push_num(&mut self, mut v: u32) {
        let mut t = [0u8; 10];
        let mut k = 0;
        loop {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        while k > 0 {
            k -= 1;
            if self.n < 47 {
                self.b[self.n] = t[k];
                self.n += 1;
            }
        }
    }
    /// 글
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// 한 카트리지 자리의 영속 데이터 선언 (9.0.23 `MsxPersist`)
#[derive(Clone, Copy, Debug)]
pub struct Decl {
    pub fmt: Fmt,
    /// true = 파일 이름 = 롬 파일 이름(확장자 뺌) + `name`. false = `name` 그대로
    pub from_rom: bool,
    name: Name,
    /// 저장 길이 (Pac 은 8190)
    pub size: u32,
    /// 읽을 때 최대 (머리 없는 PAC 은 8192)
    pub load_max: u32,
}

impl Decl {
    /// 고정 이름 또는 롬 이름 뒤 확장자 (`.sram`·`.flash`)
    pub fn name(&self) -> &str {
        self.name.as_str()
    }
}

/// PAC 파일 머리 (blueMSX 와 같음)
pub const PAC_HDR: &[u8; 16] = b"PAC2 BACKUP DATA";

/// 9.0.23 `msx_cart_persist` 의 표. `builtin` = 기종 내장 자리, `has_rom` = 카트리지 슬롯에 롬 파일을 넣었음, `special` = 특수 카트리지 메뉴로 넣음.
/// 없으면 `None`
pub fn decl(mapper: Mapper, builtin: bool, size: u32, sram_kb: u8, has_rom: bool, special: bool) -> Option<Decl> {
    use Mapper::*;
    let raw = |name: Name, size: u32, from_rom: bool| Decl { fmt: Fmt::Raw, from_rom, name, size, load_max: size };
    let flash = |name: Name, size: u32, from_rom: bool| Decl { fmt: Fmt::Flash, from_rom, name, size, load_max: size };
    Some(match mapper {
        FmPac | Pac => Decl {
            fmt: Fmt::Pac,
            from_rom: false,
            name: Name::new(match (mapper == FmPac, builtin) {
                (true, true) => "FMPAC_builtin.pac",
                (true, false) => "FMPAC.pac",
                (false, true) => "PAC_builtin.pac",
                (false, false) => "PAC.pac",
            }),
            size: 8190,
            load_max: 8192,
        },
        Ascii8Sram | Ascii16Sram | GameMaster2 => {
            if !has_rom {
                return None; // 게임 배터리 SRAM: 롬 이름.sram (내장 자리는 안 남김)
            }
            raw(Name::new(".sram"), if mapper == Ascii8Sram && sram_kb == 32 { 32768 } else { 8192 }, true)
        }
        Ascii16X | Yamanooto | FrScc => {
            if has_rom {
                flash(Name::new(".flash"), size, true)
            } else if special {
                flash(Name::new(if mapper == Ascii16X { "ASCII16-X.flash" } else if mapper == FrScc { "FlashROM_SCC.flash" } else { "Yamanooto.flash" }), size, false)
            } else {
                return None;
            }
        }
        Hbi55 => raw(Name::new(if builtin { "HBI-55_builtin.sram" } else { "HBI-55.sram" }), 4096, false),
        FsCa1 => raw(Name::new("FS-CA1.sram"), 8192, false),
        EseRam | MfrScc | MfrSccP | EseScc | MegaScsi | WaveScsi | MatraInk => {
            if has_rom && !special {
                raw(Name::new(".sram"), size, true) // 롬 파일을 이 매퍼로 넣음
            } else if mapper == MfrScc {
                raw(Name::new("MegaFlashROM_SCC.flash"), size, false)
            } else if mapper == MfrSccP {
                raw(Name::new("MegaFlashROM_SCCplus.flash"), size, false)
            } else {
                let mut n = Name::new(match mapper {
                    EseScc => "EseSCC_",
                    MegaScsi => "MegaSCSI_",
                    WaveScsi => "WaveSCSI_",
                    _ => "EseRAM_", // MatraInk 도 예전 이름 그대로
                });
                n.push_num(size / 1024);
                n.push("KB.sram");
                raw(n, size, false)
            }
        }
        _ => return None,
    })
}

/// 롬 파일 경로에서 저장 파일 경로를 만든다: `SRAM/` + (`from_rom` 이면 파일 이름에서 마지막 `.` 앞까지) + 꼬리. 돌려주는 값 = 쓴 길이.
/// `rom_path` 는 `\`·`/` 구분, 마지막 이름만 쓴다 (9.0.23 `sram_path`: 이름은 48 글자 안, 확장자는 이름 첫 글자 뒤의 마지막 `.` 부터 뺌)
pub fn file_path(d: &Decl, rom_path: &str, out: &mut [u8]) -> usize {
    fn put(out: &mut [u8], n: &mut usize, c: u8) {
        if *n < out.len() {
            out[*n] = c;
            *n += 1;
        }
    }
    let mut n = 0;
    for &c in b"SRAM/" {
        put(out, &mut n, c);
    }
    if !d.from_rom {
        for &c in d.name().as_bytes() {
            put(out, &mut n, c);
        }
        return n;
    }
    let base = rom_path.rsplit(['\\', '/']).next().unwrap_or("");
    let l = n;
    for &c in base.as_bytes().iter().take(out.len().saturating_sub(l + 6)) {
        put(out, &mut n, c);
    }
    let mut i = n;
    while i > l + 1 {
        i -= 1;
        if out[i] == b'.' {
            n = i; // 확장자 빼기
            break;
        }
    }
    for &c in d.name().as_bytes() {
        put(out, &mut n, c);
    }
    n
}

/// 펌웨어 SRAM 파일 경로: `SRAM/<기종 이름>.fwsram`
pub fn fw_path(machine: &str, out: &mut [u8]) -> usize {
    let mut n = 0;
    for &c in b"SRAM/".iter().chain(machine.as_bytes()).chain(b".fwsram".iter()) {
        if n < out.len() {
            out[n] = c;
            n += 1;
        }
    }
    n
}

// ------------------------------------------------------------ 카트리지 메모리 접근 (기계 위)

/// 카트리지 자리 `n` 의 영속 선언 (`has_rom`·`special` = 셸이 아는 사실). 없는 자리·저장 대상 아님이면 `None`
pub fn cart_decl<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize, has_rom: bool, special: bool) -> Option<Decl> {
    let c = m.dev.slots.carts.get(n)?.as_ref()?;
    decl(c.mapper, c.internal, c.size, c.sram_kb, has_rom, special)
}

/// 바뀌어서 저장이 기다리나 (HBI-55 는 자기 표시, 나머지는 `sram_dirty`)
pub fn cart_dirty<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    m.dev.slots.carts.get(n).and_then(|c| c.as_ref()).is_some_and(|c| if c.mapper == Mapper::Hbi55 { c.hbi_dirty } else { c.sram_dirty })
}

/// 저장했으니 "바뀜" 표시를 지운다 (플래시 조각 표시는 9.0.23 도 안 지움 — 다음 저장에 앞서 바뀐 조각도 계속 들어감)
pub fn clear_cart_dirty<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize) {
    if let Some(Some(c)) = m.dev.slots.carts.get_mut(n) {
        c.sram_dirty = false;
        c.hbi_dirty = false;
    }
}

/// 걸어 둔 저장이 실패했으니 "바뀜" 표시를 다시 올린다
pub fn mark_cart_dirty<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize) {
    if let Some(Some(c)) = m.dev.slots.carts.get_mut(n) {
        if c.mapper == Mapper::Hbi55 {
            c.hbi_dirty = true;
        } else {
            c.sram_dirty = true;
        }
    }
}

fn data_of<'x>(c: &'x Cart, mem: &'x crate::mem::MemoryMap<'_>, d: &Decl) -> &'x [u8] {
    let all: &[u8] = match c.mapper {
        Mapper::FmPac | Mapper::Pac | Mapper::Ascii8Sram | Mapper::Ascii16Sram | Mapper::GameMaster2 | Mapper::FsCa1 => c.sram_bytes(mem),
        Mapper::Hbi55 => &c.hbi_sram[..],
        _ => c.rom_bytes(mem),
    };
    &all[..all.len().min(d.size as usize)]
}

/// 저장할 바이트 (`Raw` 는 그대로 쓰면 되고, `Pac` 은 [`PAC_HDR`] 뒤에 붙여 쓰고, `Flash` 는 [`flash_image`] 로)
pub fn cart_bytes<'x, O: IoObserver>(m: &'x Machine<'_, Msx<'_, O>>, n: usize, d: &Decl) -> Option<&'x [u8]> {
    let c = m.dev.slots.carts.get(n)?.as_ref()?;
    Some(data_of(c, &m.mem, d))
}

/// 저장 파일 내용(`file`, 플래시가 아닐 때)을 카트리지에 불러온다 (9.0.23 `sram_load`: 바뀜 표시 안 올림, 창 다시 맞춤).
/// `Pac` 은 머리가 있으면 머리 뒤에서 최대 `size`(8190)바이트, 없으면 앞에서 `load_max`(8192)바이트. 그 밖은 앞에서 `load_max` 바이트까지
pub fn cart_load<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, d: &Decl, file: &[u8]) {
    if d.fmt == Fmt::Flash {
        return;
    }
    let Some(Some(c)) = m.dev.slots.carts.get_mut(n) else { return };
    let (src, max) = if d.fmt == Fmt::Pac && file.len() >= 16 && &file[..16] == PAC_HDR { (&file[16..], d.size as usize) } else { (file, d.load_max as usize) };
    let dst: &mut [u8] = match c.mapper {
        Mapper::FmPac | Mapper::Pac | Mapper::Ascii8Sram | Mapper::Ascii16Sram | Mapper::GameMaster2 | Mapper::FsCa1 => c.sram_bytes_mut(&mut m.mem),
        Mapper::Hbi55 => &mut c.hbi_sram[..],
        _ => c.rom_bytes_mut(&mut m.mem),
    };
    let k = src.len().min(max).min(dst.len());
    dst[..k].copy_from_slice(&src[..k]);
    c.sram_dirty = false;
    c.hbi_dirty = false;
    m.remap();
}

// ------------------------------------------------------------ 플래시 (XFL1)

/// 조각이 이만큼 넘으면 칩 전체를 저장 (9.0.23 `FL_REC_MAX`)
pub const FL_REC_MAX: usize = 127;
/// 플래시 저장 이미지 버퍼 크기 (머리 16 + 조각 127개 × (2 + 8192))
pub const FL_IMAGE_MAX: usize = 16 + FL_REC_MAX * (2 + 8192);

/// 플래시 저장 방식
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashSave {
    /// 바뀐 조각만 담은 `XFL1` 이미지 (돌려준 길이만큼이 `out` 앞에)
    Fragments(usize),
    /// 조각이 너무 많음 — 칩 전체(`size` 바이트)를 그대로 저장
    Whole,
}

/// 9.0.23 `flash_file_save` 의 파일 내용 만들기: 머리 `"XFL1"` + 롬 크기(4바이트) + 조각 수(2바이트) + 매퍼 번호+1(1바이트) + 0 5바이트, 조각마다 번호(2바이트) + 8192바이트.
/// `chip` = 카트리지 롬 버퍼([`cart_bytes`]). 조각이 [`FL_REC_MAX`] 개를 넘으면 [`FlashSave::Whole`]
pub fn flash_image(c: &Cart, chip: &[u8], out: &mut [u8]) -> FlashSave {
    let total = (c.size as usize).div_ceil(8192);
    let is_dirty = |k: usize| c.fl_dirty.get(k >> 3).is_some_and(|b| b & (1 << (k & 7)) != 0);
    let cnt = (0..total).filter(|&k| is_dirty(k)).count();
    if cnt > FL_REC_MAX || out.len() < 16 + cnt * (2 + 8192) {
        return FlashSave::Whole;
    }
    out[..4].copy_from_slice(b"XFL1");
    out[4..8].copy_from_slice(&c.size.to_le_bytes());
    out[8..10].copy_from_slice(&(cnt as u16).to_le_bytes());
    out[10..16].fill(0);
    out[10] = (c.mapper as u8).wrapping_add(1);
    for (i, k) in (0..total).filter(|&k| is_dirty(k)).enumerate() {
        let r = 16 + i * (2 + 8192);
        out[r] = k as u8;
        out[r + 1] = (k >> 8) as u8;
        out[r + 2..r + 2 + 8192].copy_from_slice(&chip[k * 8192..(k + 1) * 8192]);
    }
    FlashSave::Fragments(16 + cnt * (2 + 8192))
}

/// 플래시 저장 파일의 종류 (9.0.23 `flash_file_load` 의 판정)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlashFile {
    /// 못 씀 (다른 매퍼·크기 불일치·깨짐 …)
    Reject,
    /// `XFL1` 조각 파일 — 파일 전체를 읽어 [`flash_apply`]
    Fragments,
    /// 칩 크기(또는 2 MiB 보다 크고 칩보다 작은 옛 롬 크기) 통째 — 앞에서부터 칩 메모리에 읽어 [`flash_mark_all`]
    Whole,
}

/// 파일 머리(앞 16바이트 이상)와 파일 크기로 종류를 가린다
pub fn flash_file_kind(c: &Cart, head: &[u8], file_size: u32) -> FlashFile {
    if file_size == 0 {
        return FlashFile::Reject;
    }
    if head.len() >= 16 && &head[..4] == b"XFL1" {
        let rs = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
        let cnt = u32::from(u16::from_le_bytes([head[8], head[9]]));
        if rs > c.size || cnt as usize > FL_REC_MAX || file_size != 16 + cnt * (2 + 8192) {
            return FlashFile::Reject;
        }
        if head[10] != 0 && head[10] != (c.mapper as u8).wrapping_add(1) {
            return FlashFile::Reject; // 다른 매퍼로 저장한 조각은 롬을 망가뜨림
        }
        FlashFile::Fragments
    } else if file_size == c.size || (file_size as usize > crate::msx::ROM_MAX && file_size < c.size) {
        FlashFile::Whole
    } else {
        FlashFile::Reject
    }
}

/// `XFL1` 파일 전체(`file`)를 칩 메모리 `chip` 에 덮고 조각 표시를 올린다 (`flash_file_load`). 예전 판은 롬 파일 크기로 감싸 저장했으므로 그 번호도 제자리로 보정
pub fn flash_apply(c: &mut Cart, chip: &mut [u8], file: &[u8]) {
    if file.len() < 16 {
        return;
    }
    let rs = u32::from_le_bytes([file[4], file[5], file[6], file[7]]);
    let cnt = u32::from(u16::from_le_bytes([file[8], file[9]])) as usize;
    for i in 0..cnt {
        let Some(r) = file.get(16 + i * (2 + 8192)..16 + (i + 1) * (2 + 8192)) else { break };
        let mut k = u32::from(r[0]) | (u32::from(r[1]) << 8);
        if rs < c.size && u64::from(k) * 8192 < u64::from(c.size - rs) {
            k += rs / 8192;
        }
        if (u64::from(k) + 1) * 8192 > u64::from(c.size) {
            continue;
        }
        chip[k as usize * 8192..(k as usize + 1) * 8192].copy_from_slice(&r[2..]);
        c.fl_dirty[(k >> 3) as usize] |= 1 << (k & 7);
    }
    c.sram_dirty = false;
}

/// 칩 통째 파일을 읽었을 때: 모든 조각을 바뀐 것으로 표시
pub fn flash_mark_all(c: &mut Cart) {
    c.fl_dirty = [0xFF; 256];
    c.sram_dirty = false;
}

/// 플래시 카트리지 `n` 의 `XFL1`/전체 저장을 위한 칩 메모리 (불러오기용 가변). 없으면 `None`
pub fn flash_chip_mut<'x, O: IoObserver>(m: &'x mut Machine<'_, Msx<'_, O>>, n: usize) -> Option<(&'x mut Cart, &'x mut [u8])> {
    let c = m.dev.slots.carts.get_mut(n)?.as_mut()?;
    let chip = c.rom_bytes_mut(&mut m.mem);
    Some((c, chip))
}

// ------------------------------------------------------------ 기종 펌웨어 SRAM

/// 펌웨어 SRAM 영속 데이터의 전체 길이 (펌웨어 SRAM + Matsushita 2 KiB). 둘 다 없으면 0 (9.0.23 `msx_fw_persist`)
pub fn fw_total<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> usize {
    let a = m.dev.fw_sram(&m.mem).len();
    if a == 0 && !m.dev.sys.mat_on {
        return 0;
    }
    a + 2048
}

/// 펌웨어 SRAM 이 바뀌어 저장이 기다리나
pub fn fw_dirty<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> bool {
    m.dev.fw_sram_dirty() || m.dev.sys.mat_dirty
}

/// 저장 이미지 (펌웨어 SRAM 뒤에 Matsushita 2048 바이트) 를 `out` 앞에 만들고 길이를 돌려준다 (`out` 이 모자라면 0)
pub fn fw_image<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, out: &mut [u8]) -> usize {
    let total = fw_total(m);
    let a = m.dev.fw_sram(&m.mem);
    if total == 0 || out.len() < total {
        return 0;
    }
    out[..a.len()].copy_from_slice(a);
    out[a.len()..total].copy_from_slice(m.dev.mat_sram());
    total
}

/// 저장했으니 지움
pub fn clear_fw_dirty<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    m.dev.clear_fw_sram_dirty();
    m.dev.sys.mat_dirty = false;
}

/// 걸어 둔 펌웨어 SRAM 저장이 실패했으니 "바뀜" 표시를 다시 올린다 (저장은 두 부분을 늘 함께 쓰므로 한 표시면 됨)
pub fn mark_fw_dirty<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    m.dev.sys.mat_dirty = true;
}

/// 저장 파일을 불러온다 — 길이가 정확히 [`fw_total`] 일 때만 (9.0.23 `fw_sram_load`). 바뀜 표시는 안 올림, 창 다시 맞춤
pub fn fw_load<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, file: &[u8]) -> bool {
    let total = fw_total(m);
    if total == 0 || file.len() != total {
        return false;
    }
    let a = total - 2048;
    m.dev.fw_sram_mut(&mut m.mem).copy_from_slice(&file[..a]);
    m.dev.mat_sram_mut().copy_from_slice(&file[a..]);
    clear_fw_dirty(m);
    m.remap();
    true
}


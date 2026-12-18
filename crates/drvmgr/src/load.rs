// made in Kim.T.W. 수정일 : 2026-12-19
//! .DRV 올리기: PE 를 펼치고([`crate::pe`]) 진입점을 불러 드라이버 함수 표를 받고, 표를 하나하나 확인한다 (종류와 상관없는 공통 부분).
//!
//! 확인하는 것: 표지 "XDRV", ABI 판 ≥ 1 (옛 판도 영원히 받는다 — 지금은 v1 뿐), 표 크기, 장치 종류(블록이 놓인 종류 폴더와 같아야 함),
//! 함수 칸 21 개가 모두 이미지 안을 가리키는지, 이름·장치 표가 이미지 안인지. 하나라도 틀리면 쓰지 않는다.

use drvabi::{ABI_MAX, ABI_V1, DRV_MAGIC, DrvApi, ENTRY_MAGIC, EntryFn, PciId, V1_FN_OFF, V1_FNS};

use crate::pe::{self, PeErr};

/// 못 올린 까닭
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadErr {
    Pe(PeErr),
    /// 진입점이 표를 주지 않음 (0)
    NoTable,
    /// 표가 틀림 (어느 칸)
    Table(&'static str),
    /// 장치 종류가 다름
    Class { want: u32, got: u32 },
    /// 이 X86MSX 가 아직 받지 않는 종류 (지금은 WIFI 만)
    ClassUnsupported(u32),
}

impl LoadErr {
    /// 기록용 한 낱말
    pub fn word(self) -> &'static str {
        match self {
            LoadErr::Pe(PeErr::Imports) => "imports",
            LoadErr::Pe(PeErr::Reloc(_)) => "reloc",
            LoadErr::Pe(_) => "pe",
            LoadErr::NoTable => "no_table",
            LoadErr::Table(w) => w,
            LoadErr::Class { .. } => "class",
            LoadErr::ClassUnsupported(_) => "class-unsupported",
        }
    }
}

/// 올린 드라이버
#[derive(Clone, Copy)]
pub struct Loaded {
    pub api: &'static DrvApi,
    pub base: usize,
    pub image_size: usize,
    pub abi: u32,
    pub class: u32,
    pub name: &'static str,
    pub ids: &'static [PciId],
    pub relocs: usize,
}

fn rd32(m: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(m.get(o..o + 4)?.try_into().ok()?))
}
fn rd64(m: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(m.get(o..o + 8)?.try_into().ok()?))
}

/// 모든 종류가 같이 쓰는 표 머리 크기 (표지·판·크기·종류·블록 판·이름·장치 표·BAR·DMA — `DrvApi` 의 앞 80 바이트)
pub const HEADER: usize = V1_FN_OFF;

/// 펼친 이미지 `m`(주소 `base`) 안의 표 자리 `off` 를 확인한다. 됐으면 (판, 종류)
/// 1) 공통 머리(모든 종류) 2) 종류마다의 규칙 (지금은 WIFI 만 — 함수 21 칸·v1 크기, 다른 종류는 `class-unsupported`)
///
/// 표의 판정은 그 표가 알리는 판으로만 한다 (호스트가 아는 가장 높은 판 `ABI_MAX` 와 상관없음) — 그래서 X86MSX 가 판을 올려도 옛 v1 파일은 그대로 받는다.
pub fn check_table(m: &[u8], base: u64, off: usize, want_class: u32) -> Result<(u32, u32), LoadErr> {
    let in_img = |a: u64, len: u64| a >= base && a.checked_add(len).is_some_and(|e| e <= base + m.len() as u64);
    // ---- 공통 머리
    if !off.is_multiple_of(8) || off + HEADER > m.len() {
        return Err(LoadErr::Table("place"));
    }
    if rd32(m, off) != Some(DRV_MAGIC) {
        return Err(LoadErr::Table("magic"));
    }
    let abi = rd32(m, off + 4).unwrap_or(0);
    let size = rd32(m, off + 8).unwrap_or(0) as usize;
    let class = rd32(m, off + 12).unwrap_or(0);
    // 판: v1 부터 받는다 (옛 판은 영원히). 이 X86MSX 보다 높은 판은 앞부분(v1 모양)만 쓴다 — 드라이버가 호스트 판을 보고 맞춰야 함
    if abi < ABI_V1 {
        return Err(LoadErr::Table("abi"));
    }
    if size < HEADER || off + size > m.len() {
        return Err(LoadErr::Table("size"));
    }
    if class != want_class {
        return Err(LoadErr::Class { want: want_class, got: class });
    }
    let (name, name_len) = (rd64(m, off + 24).unwrap_or(0), rd64(m, off + 32).unwrap_or(0));
    let (ids, ids_len) = (rd64(m, off + 40).unwrap_or(0), rd64(m, off + 48).unwrap_or(0));
    if name_len == 0 || name_len > 96 || !in_img(name, name_len) {
        return Err(LoadErr::Table("name"));
    }
    if ids_len > 64 || ids % 2 != 0 || !in_img(ids, ids_len * 4) {
        return Err(LoadErr::Table("ids"));
    }
    let no = (name - base) as usize;
    if core::str::from_utf8(&m[no..no + name_len as usize]).is_err() {
        return Err(LoadErr::Table("name"));
    }
    // ---- 종류마다의 규칙
    match class {
        drvabi::CLASS_WIFI => {
            // v1 파일은 표 크기가 v1 그대로여야 하고, 더 새 판 파일은 v1 보다 작지 않으면 앞부분(v1 모양)만 쓴다.
            // (예전 규칙 `abi <= ABI_MAX && size != v1` 은 ABI_MAX 가 2 가 되면 바른 v2 표를 거절했다 — 2026-12-18 QEMU 시험 블록 때 고침)
            let v1 = core::mem::size_of::<DrvApi>();
            if (abi == ABI_V1 && size != v1) || size < v1 {
                return Err(LoadErr::Table("size"));
            }
            for i in 0..V1_FNS {
                let f = rd64(m, off + V1_FN_OFF + 8 * i).unwrap_or(0);
                if !in_img(f, 1) {
                    return Err(LoadErr::Table("fn"));
                }
            }
        }
        drvabi::CLASS_BOARD => crate::board::check_fns(m, base, off, abi, size)?,
        c => return Err(LoadErr::ClassUnsupported(c)),
    }
    Ok((abi, class))
}

/// .DRV 바이트 `img` 를 `mem` 에 펼쳐 진입점을 부르고 표를 확인한다.
///
/// # Safety
/// `mem` 은 실행할 수 있는 메모리여야 하고(UEFI 는 LoaderCode 쪽), 이 함수가 받은 뒤로 아무도 만지지 않고 풀지 않아야 한다
/// (드라이버 코드·정적 값이 거기에 산다). 진입점을 부르므로 `img` 는 지문을 확인한 드라이버여야 한다.
pub unsafe fn load(img: &[u8], mem: &'static mut [u8], want_class: u32) -> Result<Loaded, LoadErr> {
    let info = pe::parse(img).map_err(LoadErr::Pe)?;
    let base = mem.as_ptr() as u64;
    let relocs = pe::map(img, mem, base).map_err(LoadErr::Pe)?;
    // SAFETY: 진입점은 방금 펼치고 재배치한 이미지 안의 `efi_main` (drvabi 모양). 부르는 쪽이 실행 가능한 메모리를 줬다.
    let entry: EntryFn = unsafe { core::mem::transmute::<usize, EntryFn>(base as usize + info.entry) };
    let t = entry(ENTRY_MAGIC, u64::from(ABI_MAX));
    if t == 0 {
        return Err(LoadErr::NoTable);
    }
    let off = (t as u64).checked_sub(base).filter(|&o| o < info.image_size as u64).ok_or(LoadErr::Table("place"))? as usize;
    // 진입점이 표를 채웠을 수 있으므로 지금 메모리를 다시 읽는다
    // SAFETY: 이미지 메모리 (`m` 과 같은 곳) — 드라이버가 정적 값을 바꿨을 수 있어 새로 본다.
    let now: &[u8] = unsafe { core::slice::from_raw_parts(base as usize as *const u8, info.image_size) };
    let (abi, class) = check_table(now, base, off, want_class)?;
    // SAFETY: 위에서 자리·크기·모든 함수 칸이 이미지 안인 것을 확인한 표 (이미지는 풀지 않는다).
    let api: &'static DrvApi = unsafe { &*(t as *const DrvApi) };
    // SAFETY: 이름·장치 표는 이미지 안이고 이름은 UTF-8 인 것을 확인했다.
    let (name, ids) = unsafe {
        (
            core::str::from_utf8_unchecked(core::slice::from_raw_parts(api.name, api.name_len)),
            core::slice::from_raw_parts(api.ids, api.ids_len),
        )
    };
    Ok(Loaded { api, base: base as usize, image_size: info.image_size, abi, class, name, ids, relocs })
}


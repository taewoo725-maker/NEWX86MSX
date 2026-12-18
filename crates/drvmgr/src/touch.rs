// made in Kim.T.W. 수정일 : 2026-12-19
//! 터치패드 블록(TOUCH, 종류 번호 3)의 관리자 쪽 처리: 올리기·표 확인·호스트 다리·엔진.
//!
//! - [`check_touch_table`]·[`load_touch`]: 공통 PE 적재기([`crate::pe`])로 펼치고 **터치 표**([`drvabi::touch::TouchApi`])를 확인한다
//!   (머리 80 바이트는 무선랜 표와 같고, 크기·함수 6 칸·DMA 없음이 터치만의 규칙). `load.rs` 를 고치지 않는다.
//! - [`TouchSlot`]: 올린 블록 하나를 붙박이 터치패드 길에 붙인다. `drvabi::touch::TouchSource` 를 구현하므로
//!   `hal::uefi::i2ctp::set_block_source` 에 그대로 건네면 된다. 호스트 표([`drvabi::HostApi`])를 만들어 주고,
//!   **`delay_us`·설정 공간은 `probe` 동안만** 되게 막는다(걸음에서 부르면 0 을 돌려주고 위반으로 센다).
//! - 어떤 실패든 `Err` 로만 돌려준다 — 부른 쪽(hal)이 같은 부팅 안에서 붙박이 길로 이어간다.
//! - 맞는 블록 고르기: [`ini_serves_hid`] (BLOCK.INI 의 `Ids=ACPI:<HID>` 가 컨트롤러의 ACPI 이름과 같은가).

use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

use drvabi::touch::{
    PROBE_NOT_OPEN, TOUCH_FN_OFF, TOUCH_V1_FNS, TouchApi, TouchAttach, TouchEngine, TouchHw, TouchInfo, TouchMove, TouchSource, TouchStat,
};
use drvabi::{ABI_MAX, ABI_V1, CLASS_TOUCH, Ctx, DRV_MAGIC, DrvFiles, ENTRY_MAGIC, EntryFn, HOST_MAGIC, HostApi, PciId};

use crate::ini::{BlockIni, OtherId};
use crate::load::{HEADER, LoadErr};
use crate::pe;

/// `attach` 가 돌려주는 값: 맞는 블록(.DRV)이 없다
pub const NO_BLOCK: i32 = -100;
/// 이미 블록 하나를 붙였다
pub const BUSY: i32 = -101;
/// `open` 이 거절했다
pub const OPEN_FAILED: i32 = -102;

/// 올린 터치 블록 (적재 결과)
#[derive(Clone, Copy)]
pub struct LoadedTouch {
    pub api: &'static TouchApi,
    pub base: usize,
    pub image_size: usize,
    pub abi: u32,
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

/// 컨트롤러의 ACPI 이름(`AMDI0010` 등, 0 으로 끝나는 9 칸)을 글로
pub fn hid_str(h: &[u8; 9]) -> &str {
    let n = h.iter().position(|&c| c == 0).unwrap_or(h.len());
    core::str::from_utf8(&h[..n]).unwrap_or("")
}

/// BLOCK.INI 의 `Ids=ACPI:<HID>` 칸 가운데 컨트롤러의 ACPI 이름과 같은 것이 있는가 (대소문자 상관없음)
pub fn ini_serves_hid(ini: &BlockIni, hid: &[u8; 9]) -> bool {
    let h = hid_str(hid);
    !h.is_empty() && ini.other.iter().flatten().any(|o| matches!(o, OtherId::Acpi(..)) && o.acpi_hid().is_some_and(|x| x.eq_ignore_ascii_case(h)))
}

/// 펼친 이미지 `m`(주소 `base`) 안의 터치 표 자리 `off` 를 확인한다. 됐으면 표의 판.
/// 공통 머리(표지·판·크기·종류=TOUCH·이름·장치 표) + 터치 규칙(크기 = v1 크기, 함수 6 칸이 이미지 안, DMA 요구 0).
pub fn check_touch_table(m: &[u8], base: u64, off: usize) -> Result<u32, LoadErr> {
    let in_img = |a: u64, len: u64| a >= base && a.checked_add(len).is_some_and(|e| e <= base + m.len() as u64);
    if !off.is_multiple_of(8) || off + HEADER > m.len() {
        return Err(LoadErr::Table("place"));
    }
    if rd32(m, off) != Some(DRV_MAGIC) {
        return Err(LoadErr::Table("magic"));
    }
    let abi = rd32(m, off + 4).unwrap_or(0);
    let size = rd32(m, off + 8).unwrap_or(0) as usize;
    let class = rd32(m, off + 12).unwrap_or(0);
    if abi < ABI_V1 {
        return Err(LoadErr::Table("abi"));
    }
    if size < HEADER || off + size > m.len() {
        return Err(LoadErr::Table("size"));
    }
    if class != CLASS_TOUCH {
        return Err(LoadErr::Class { want: CLASS_TOUCH, got: class });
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
    // 판 규칙은 무선랜·소리와 같다: v1 은 크기가 v1 그대로, 더 새 판은 v1 보다 작지 않으면 앞부분(v1 모양)만 쓴다
    let v1 = core::mem::size_of::<TouchApi>();
    if (abi == ABI_V1 && size != v1) || size < v1 {
        return Err(LoadErr::Table("size"));
    }
    // 터치패드 블록은 DMA 가 없다 (BAR·UC·DMA 요구가 모두 0)
    if rd32(m, off + 56) != Some(0) || rd64(m, off + 64) != Some(0) || rd64(m, off + 72) != Some(0) {
        return Err(LoadErr::Table("bar"));
    }
    for i in 0..TOUCH_V1_FNS {
        let f = rd64(m, off + TOUCH_FN_OFF + 8 * i).unwrap_or(0);
        if !in_img(f, 1) {
            return Err(LoadErr::Table("fn"));
        }
    }
    Ok(abi)
}

/// .DRV 바이트 `img` 를 `mem` 에 펼쳐 진입점을 부르고 터치 표를 확인한다 ([`crate::load::load`] 의 터치판).
///
/// # Safety
/// `mem` 은 실행할 수 있는 메모리여야 하고(UEFI 는 LoaderCode 쪽), 이 함수가 받은 뒤로 아무도 만지지 않고 풀지 않아야 한다.
/// 진입점을 부르므로 `img` 는 지문을 확인한 드라이버여야 한다.
pub unsafe fn load_touch(img: &[u8], mem: &'static mut [u8]) -> Result<LoadedTouch, LoadErr> {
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
    // SAFETY: 이미지 메모리 (`mem` 과 같은 곳) — 드라이버가 정적 값을 바꿨을 수 있어 새로 본다.
    let now: &[u8] = unsafe { core::slice::from_raw_parts(base as usize as *const u8, info.image_size) };
    let abi = check_touch_table(now, base, off)?;
    // SAFETY: 위에서 자리·크기·모든 함수 칸이 이미지 안인 것을 확인한 표 (이미지는 풀지 않는다).
    let api: &'static TouchApi = unsafe { &*(t as *const TouchApi) };
    Ok(unsafe { loaded_from(api, base as usize, info.image_size, abi, relocs) })
}

/// 이미 확인한 표에서 [`LoadedTouch`] 를 만든다 (이름·장치 표 읽기).
///
/// # Safety
/// `api` 는 [`check_touch_table`] 을 통과한 표이거나, 같은 모양으로 읽을 수 있는 정적 표여야 한다 (이름은 UTF-8, 장치 표는 읽을 수 있음).
pub unsafe fn loaded_from(api: &'static TouchApi, base: usize, image_size: usize, abi: u32, relocs: usize) -> LoadedTouch {
    // SAFETY: 부르는 쪽의 약속 — 이름·장치 표가 읽을 수 있는 이미지 안
    let (name, ids) = unsafe {
        (core::str::from_utf8_unchecked(core::slice::from_raw_parts(api.name, api.name_len)), core::slice::from_raw_parts(api.ids, api.ids_len))
    };
    LoadedTouch { api, base, image_size, abi, name, ids, relocs }
}

// ---------------------------------------------------------------- 호스트 다리 + 붙이기

/// 호스트 표의 `ctx` 가 가리키는 것
struct Bridge {
    hw: Option<&'static dyn TouchHw>,
    /// `probe` 동안만 참 — 이때만 `delay_us`·설정 공간이 된다
    probing: AtomicBool,
    /// `probe` 밖에서 기다림·설정 공간을 부른 횟수 (블록의 규칙 위반)
    violations: AtomicU32,
}

fn bridge<'a>(c: Ctx) -> &'a Bridge {
    // SAFETY: `TouchSlot::attach` 가 건넨 `Bridge` 의 주소 (슬롯은 정적이라 끝까지 산다).
    unsafe { &*(c as *const Bridge) }
}

extern "efiapi" fn h_r8(_: Ctx, _: u32) -> u8 {
    0
}
extern "efiapi" fn h_r16(_: Ctx, _: u32) -> u16 {
    0
}
extern "efiapi" fn h_r32(c: Ctx, o: u32) -> u32 {
    bridge(c).hw.map_or(0, |h| h.r32(o))
}
extern "efiapi" fn h_w8(_: Ctx, _: u32, _: u8) {}
extern "efiapi" fn h_w16(_: Ctx, _: u32, _: u16) {}
extern "efiapi" fn h_w32(c: Ctx, o: u32, v: u32) {
    if let Some(h) = bridge(c).hw {
        h.w32(o, v)
    }
}
extern "efiapi" fn h_dma_read(_: Ctx, _: usize, _: *mut u8, _: usize) {}
extern "efiapi" fn h_dma_write(_: Ctx, _: usize, _: *const u8, _: usize) {}
extern "efiapi" fn h_dma_addr(_: Ctx, _: usize) -> u64 {
    0
}
extern "efiapi" fn h_dma_size(_: Ctx) -> usize {
    0
}
extern "efiapi" fn h_ms(_: Ctx) -> u32 {
    0
}
extern "efiapi" fn h_delay_us(c: Ctx, us: u32) {
    let b = bridge(c);
    if !b.probing.load(Ordering::Acquire) {
        b.violations.fetch_add(1, Ordering::Relaxed);
        return; // 걸음은 기다리지 않는다 — 기다림을 뺏는다
    }
    if let Some(h) = b.hw {
        h.delay_us(us)
    }
}
extern "efiapi" fn h_fence(_: Ctx) {
    core::sync::atomic::fence(Ordering::SeqCst);
}
extern "efiapi" fn h_log(c: Ctx, p: *const u8, len: usize) {
    if p.is_null() || len > 200 {
        return;
    }
    // SAFETY: 블록이 건넨 UTF-8 글 (길이는 위에서 거름) — 아니면 아래에서 버린다.
    let s = unsafe { core::slice::from_raw_parts(p, len) };
    if let (Some(h), Ok(t)) = (bridge(c).hw, core::str::from_utf8(s)) {
        h.log(t)
    }
}
extern "efiapi" fn h_cfg_read(c: Ctx, o: u32) -> u32 {
    let b = bridge(c);
    if !b.probing.load(Ordering::Acquire) {
        b.violations.fetch_add(1, Ordering::Relaxed);
        return 0;
    }
    b.hw.map_or(0, |h| h.cfg_r(o))
}
extern "efiapi" fn h_cfg_write(c: Ctx, o: u32, v: u32) {
    let b = bridge(c);
    if !b.probing.load(Ordering::Acquire) {
        b.violations.fetch_add(1, Ordering::Relaxed);
        return;
    }
    if let Some(h) = b.hw {
        h.cfg_w(o, v)
    }
}
extern "efiapi" fn h_fatal(c: Ctx, p: *const u8, len: usize) {
    h_log(c, p, len);
}

struct Inner {
    bridge: Bridge,
    host: Option<HostApi>,
    eng: Option<BlockEngine>,
}

/// 터치 블록 하나를 붙이는 자리 (정적으로 둔다 — 호스트 표의 `ctx` 가 이 안을 가리키므로 옮기면 안 된다)
pub struct TouchSlot {
    inner: UnsafeCell<Inner>,
    used: AtomicBool,
}

// SAFETY: `attach` 는 부팅 때 메인 코어 하나에서만 부르고(`used` 가 겹침을 막는다), 그 뒤 엔진은 읽는 코어 하나만 만진다 (`Bridge` 의 안쪽은 원자값).
unsafe impl Sync for TouchSlot {}

impl TouchSlot {
    pub const fn new() -> Self {
        Self {
            inner: UnsafeCell::new(Inner { bridge: Bridge { hw: None, probing: AtomicBool::new(false), violations: AtomicU32::new(0) }, host: None, eng: None }),
            used: AtomicBool::new(false),
        }
    }

    /// `probe` 밖에서 블록이 기다림·설정 공간을 부른 횟수 (0 이어야 한다)
    pub fn violations(&self) -> u32 {
        // SAFETY: 원자값만 읽는다.
        unsafe { (*self.inner.get()).bridge.violations.load(Ordering::Relaxed) }
    }

    /// 올린 블록 `api` 를 `hw` 위에서 켠다: `open` → `probe`. 됐으면 엔진과 알림, 안 됐으면 `Err`(붙박이로).
    #[allow(clippy::mut_from_ref)] // 엔진은 이 정적 슬롯이 가진다 (`&'static self` 와 같은 수명, 한 번만 줌: `used`)
    pub fn attach_api(&'static self, api: &'static TouchApi, hw: &'static dyn TouchHw, att: &TouchAttach, files: &DrvFiles) -> Result<(&'static mut dyn TouchEngine, TouchInfo), i32> {
        if self.used.swap(true, Ordering::AcqRel) {
            return Err(BUSY);
        }
        // SAFETY: `used` 가 겹침을 막는다 (부팅 때 메인 코어 하나).
        let inner = unsafe { &mut *self.inner.get() };
        inner.bridge.hw = Some(hw);
        inner.bridge.probing.store(true, Ordering::Release);
        let ctx = &inner.bridge as *const Bridge as Ctx;
        let host = inner.host.insert(HostApi {
            magic: HOST_MAGIC,
            abi_version: ABI_V1,
            size: core::mem::size_of::<HostApi>() as u32,
            _pad: 0,
            ctx,
            r8: h_r8,
            r16: h_r16,
            r32: h_r32,
            w8: h_w8,
            w16: h_w16,
            w32: h_w32,
            dma_read: h_dma_read,
            dma_write: h_dma_write,
            dma_addr: h_dma_addr,
            dma_size: h_dma_size,
            ms: h_ms,
            delay_us: h_delay_us,
            fence: h_fence,
            log: h_log,
            cfg_read: h_cfg_read,
            cfg_write: h_cfg_write,
            fatal: h_fatal,
            reserved: [0; 16],
        });
        let mut info = TouchInfo::EMPTY;
        let r = if (api.open)(host, files) != 0 { OPEN_FAILED } else { (api.probe)(&att.desc, &mut info) };
        inner.bridge.probing.store(false, Ordering::Release);
        if r != 0 {
            (api.power_off)(1);
            inner.host = None;
            inner.bridge.hw = None;
            self.used.store(false, Ordering::Release);
            return Err(if r > 0 { PROBE_NOT_OPEN } else { r });
        }
        let e = inner.eng.insert(BlockEngine { api });
        Ok((e, info))
    }
}

impl Default for TouchSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// 켜진 블록 하나를 `TouchEngine` 으로 (함수 표를 그대로 부른다)
pub struct BlockEngine {
    api: &'static TouchApi,
}

impl TouchEngine for BlockEngine {
    fn step(&mut self, budget_us: u32, out: &mut TouchMove) -> u32 {
        (self.api.step)(budget_us, out)
    }
    fn handover(&mut self, to_io: bool) {
        (self.api.handover)(u32::from(to_io))
    }
    fn stat(&mut self) -> TouchStat {
        let mut s = TouchStat::default();
        (self.api.stat)(&mut s);
        s
    }
    fn power_off(&mut self, abort: bool) {
        (self.api.power_off)(u32::from(abort))
    }
}

/// 후보 블록 하나 (올린 것 + 자료 파일 + BLOCK.INI)
#[derive(Clone, Copy)]
pub struct Cand {
    pub loaded: LoadedTouch,
    pub files: DrvFiles,
    pub ini: &'static BlockIni,
}

/// 후보 최대 수 (AMD·인텔 블록 + 앞으로 늘 것)
pub const MAX_CANDS: usize = 4;

/// 터치 블록 한 벌: 올려 둔 후보들 가운데 컨트롤러의 ACPI 이름에 맞는 것을 붙이는 `TouchSource`.
/// 부팅 때 `new` 로 정적 칸에 두고, 후보를 `add` 한 뒤 `hal::uefi::i2ctp::set_block_source` 에 건넨다.
/// (터치 컨트롤러의 ACPI 이름은 `i2ctp::init` 이 ACPI 를 훑은 뒤에야 알므로, 부팅 때는 후보를 다 올려 두고 이름으로 고른다.)
pub struct TouchBlocks {
    slot: &'static TouchSlot,
    cands: UnsafeCell<[Option<Cand>; MAX_CANDS]>,
    /// 붙여 보기 직전에 (후보 번호) 부르는 갈고리 — 부팅 쪽이 "시도 중" 표시·감시 타이머를 그 후보에 맞게 건다 (`attach` 앞에 한 번 정함)
    notify: UnsafeCell<Option<fn(usize)>>,
    /// 마지막으로 붙여 본 후보 번호 + 1 (0 = 아직 없음)
    tried: AtomicU32,
    /// 붙여 본 것이 붙었나
    attached: AtomicBool,
}

// SAFETY: 부팅 때 메인 코어가 `add` 로 채우고(`attach` 앞), `attach`(메인 코어, `init` 안)에서만 읽는다.
unsafe impl Sync for TouchBlocks {}

impl TouchBlocks {
    pub const fn new(slot: &'static TouchSlot) -> Self {
        Self { slot, cands: UnsafeCell::new([None; MAX_CANDS]), notify: UnsafeCell::new(None), tried: AtomicU32::new(0), attached: AtomicBool::new(false) }
    }

    /// 붙여 보기 직전에 부를 갈고리 (부팅 때 메인 코어 하나, `attach` 앞)
    pub fn set_notify(&self, f: fn(usize)) {
        // SAFETY: 위 `Sync` 설명 — 부팅 때 `attach` 앞에서만.
        unsafe { *self.notify.get() = Some(f) };
    }

    /// 마지막으로 붙여 본 후보 번호 (`add` 한 차례). 이름이 맞는 후보가 없어 시도조차 안 했으면 `None`
    pub fn tried(&self) -> Option<usize> {
        (self.tried.load(Ordering::Acquire) as usize).checked_sub(1)
    }

    /// 마지막으로 붙여 본 것이 붙었나
    pub fn attached(&self) -> bool {
        self.attached.load(Ordering::Acquire)
    }

    /// 후보를 더한다 (부팅 때 메인 코어 하나, `attach` 앞). 칸이 없으면 `false`
    pub fn add(&self, c: Cand) -> bool {
        // SAFETY: 위 `Sync` 설명 — 부팅 때 `attach` 앞에서만.
        let v = unsafe { &mut *self.cands.get() };
        match v.iter_mut().find(|x| x.is_none()) {
            Some(slot) => {
                *slot = Some(c);
                true
            }
            None => false,
        }
    }

    /// 후보 수
    pub fn len(&self) -> usize {
        // SAFETY: 읽기만.
        unsafe { (*self.cands.get()).iter().flatten().count() }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl TouchSource for TouchBlocks {
    #[allow(clippy::mut_from_ref)] // 엔진은 `TouchSlot`(정적)이 가진다
    fn attach(&self, att: &TouchAttach, hw: &'static dyn TouchHw) -> Result<(&'static mut dyn TouchEngine, TouchInfo), i32> {
        // SAFETY: 위 `Sync` 설명 — `add` 는 끝났고 여기서는 읽기만.
        let v = unsafe { *self.cands.get() };
        let mut last = NO_BLOCK;
        // SAFETY: 위와 같다
        let notify = unsafe { *self.notify.get() };
        for (i, c) in v.iter().enumerate() {
            let Some(c) = c else { continue };
            if !ini_serves_hid(c.ini, &att.hid) {
                continue;
            }
            self.tried.store(i as u32 + 1, Ordering::Release);
            if let Some(f) = notify {
                f(i);
            }
            match self.slot.attach_api(c.loaded.api, hw, att, &c.files) {
                Ok(r) => {
                    self.attached.store(true, Ordering::Release);
                    return Ok(r);
                }
                Err(e) => last = e, // 이 블록은 안 됨 — 다음 후보 (같은 이름을 맡는 새 판 블록 등)
            }
        }
        Err(last)
    }
}


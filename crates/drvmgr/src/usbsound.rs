// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 오디오 블록(SOUND 종류의 USB 변형, `drvabi::usbsound`)의 관리자 쪽 처리: `Ids=` 읽기·올리기·표 확인·호스트 다리·부르는 규칙.
//!
//! - [`UsbMatch`]: BLOCK.INI 의 `Ids=` 가운데 `USB:vvvv:pppp`(장치)·`USBCLASS:cc/ss`(인터페이스 분류) 칸. 기존 `ini` 해석기는 이런 칸을 "모르는 모양"으로 버리므로
//!   이 파일이 따로 읽는다 (`ini` 는 건드리지 않음).
//! - [`check_usb_sound_table`]·[`load_usb_sound`]: 공통 PE 적재기([`crate::pe`])로 펼치고 **USB 오디오 표**([`drvabi::usbsound::UsbSoundApi`])를 확인한다.
//! - [`UsbSoundBlock`]: 올린 블록 하나. 호스트 표([`UsbSoundHost`])를 만들어 주고 부를 때마다 **예산**(제어 전송 횟수·벽시계)을 매기며 **허락한 요청만**(오디오 클래스 요청·SET_INTERFACE) 장치에 보낸다.
//! - [`UsbSoundSet`]: 올린 블록 여럿을 `io-usb` 갈고리([`UsbSoundHook`]) 하나로 묶는다. 어떤 오류든 `Failed`/`None` 으로만 돌려준다 — 부른 쪽이 같은 부팅에서 내장 해석으로 돌아간다.
//! - 부르는 때: `plan` = 부팅 열거(메인 코어, "시도 중" 표시 + 감시 타이머 안에서만), `start`·`stop`·`mute` = 소리 시작·끝·음 끄기(IO 코어, 펌웨어를 부르지 않음).
//!   소리가 나는 동안의 패킷 만들기·등시성 일정은 이 블록과 상관없이 호스트(`io-usb`)가 한다.

use core::cell::Cell;
use core::sync::atomic::{AtomicU32, Ordering};

use drvabi::sound::BlockResult;
use drvabi::usbsound::{
    CTL_BUDGET, CTL_DEV_BASE, CTL_FORBIDDEN, MAX_CTL, MAX_CTL_LEN, MAX_WALL_MS, PLAN_NOT_MINE, PLAN_OK, USB_SOUND_FN_OFF, USB_SOUND_FNS, UsbCtl, UsbDevInfo, UsbSoundApi, UsbSoundHook,
    UsbSoundHost, UsbSoundPlan, VARIANT_USB_AUDIO,
};
use drvabi::{ABI_MAX, ABI_V1, CLASS_SOUND, Ctx, DRV_MAGIC, DrvFiles, ENTRY_MAGIC, EntryFn, HOST_MAGIC, PciId};

use crate::load::{HEADER, LoadErr};
use crate::pe;
use crate::sound::TryGuard;

/// `Ids=` 한 줄에서 USB 칸 최대 수
pub const MAX_USB_IDS: usize = 8;

/// BLOCK.INI `Ids=` 의 USB 칸들
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UsbMatch {
    /// `USB:vvvv:pppp`
    pub dev: [(u16, u16); MAX_USB_IDS],
    pub n_dev: usize,
    /// `USBCLASS:cc/ss` (`ss` 가 없으면 0xFF = 아무 하위 분류)
    pub cls: [(u8, u8); MAX_USB_IDS],
    pub n_cls: usize,
}

/// 맞은 방식
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// `USB:vid:pid` 로 이 장치를 콕 집었다
    Device,
    /// 인터페이스 분류로 맞았다 (내장 해석의 "재생 장치 맞나" 확인을 거친다)
    Class,
}

fn hex(s: &str) -> Option<u32> {
    u32::from_str_radix(s.trim(), 16).ok()
}

impl UsbMatch {
    /// `BLOCK.INI` 글에서 `Ids=` 의 USB 칸을 읽는다 (PCI·ACPI 등 다른 칸은 무시)
    pub fn parse(text: &[u8]) -> Self {
        let mut m = Self::default();
        let Ok(text) = core::str::from_utf8(text) else { return m };
        for line in text.lines() {
            let l = line.trim();
            let Some((k, v)) = l.split_once('=') else { continue };
            if !k.trim().eq_ignore_ascii_case("ids") {
                continue;
            }
            for item in v.split(',') {
                let it = item.trim();
                let Some((head, rest)) = it.split_once(':') else { continue };
                if head.eq_ignore_ascii_case("USB") {
                    if let Some((a, b)) = rest.split_once(':')
                        && let (Some(vid), Some(pid)) = (hex(a).and_then(|v| u16::try_from(v).ok()), hex(b).and_then(|v| u16::try_from(v).ok()))
                        && m.n_dev < MAX_USB_IDS
                    {
                        m.dev[m.n_dev] = (vid, pid);
                        m.n_dev += 1;
                    }
                } else if head.eq_ignore_ascii_case("USBCLASS") && m.n_cls < MAX_USB_IDS {
                    let (c, s) = rest.split_once('/').map_or((rest, None), |(c, s)| (c, Some(s)));
                    if let Some(c) = hex(c).and_then(|v| u8::try_from(v).ok()) {
                        let s = match s {
                            None => Some(0xFF),
                            Some(s) => hex(s).and_then(|v| u8::try_from(v).ok()),
                        };
                        if let Some(s) = s {
                            m.cls[m.n_cls] = (c, s);
                            m.n_cls += 1;
                        }
                    }
                }
            }
        }
        m
    }

    /// 이 BLOCK.INI 가 USB 오디오 블록인가 (USB 칸이 하나라도 있다)
    pub fn is_usb(&self) -> bool {
        self.n_dev + self.n_cls > 0
    }

    /// 장치 `vid:pid` 와 설정 서술자 `cfg` 가 이 블록의 `Ids=` 에 맞는가
    pub fn matches(&self, vid: u16, pid: u16, cfg: &[u8]) -> Option<Hit> {
        if self.dev[..self.n_dev].contains(&(vid, pid)) {
            return Some(Hit::Device);
        }
        if self.n_cls == 0 {
            return None;
        }
        let mut i = 0;
        while i + 2 <= cfg.len() {
            let len = usize::from(cfg[i]);
            if len < 2 {
                break;
            }
            if cfg[i + 1] == 4 && len >= 9 && i + 7 <= cfg.len() {
                let (c, s) = (cfg[i + 5], cfg[i + 6]);
                if self.cls[..self.n_cls].iter().any(|&(cc, ss)| cc == c && (ss == 0xFF || ss == s)) {
                    return Some(Hit::Class);
                }
            }
            i += len;
        }
        None
    }
}

fn rd32(m: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(m.get(o..o + 4)?.try_into().ok()?))
}
fn rd64(m: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(m.get(o..o + 8)?.try_into().ok()?))
}

/// 올린 USB 오디오 블록 (적재 결과)
#[derive(Clone, Copy)]
pub struct LoadedUsbSound {
    pub api: &'static UsbSoundApi,
    pub base: usize,
    pub image_size: usize,
    pub abi: u32,
    pub name: &'static str,
    pub ids: &'static [PciId],
    pub relocs: usize,
}

/// 이미지 `m`(주소 `base`) 안의 USB 오디오 표 자리 `off` 를 확인한다. 됐으면 표의 판.
/// 공통 머리(표지·판·크기·종류=SOUND·이름·장치 표) + 규칙(첫 칸 `variant` = USB 오디오, 크기 = v1 크기, 함수 5 칸이 이미지 안, MMIO·DMA 요구 0).
pub fn check_usb_sound_table(m: &[u8], base: u64, off: usize) -> Result<u32, LoadErr> {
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
    if class != CLASS_SOUND {
        return Err(LoadErr::Class { want: CLASS_SOUND, got: class });
    }
    if rd32(m, off + HEADER) != Some(VARIANT_USB_AUDIO) {
        return Err(LoadErr::Table("variant"));
    }
    let (name, name_len) = (rd64(m, off + 24).unwrap_or(0), rd64(m, off + 32).unwrap_or(0));
    let (ids, ids_len) = (rd64(m, off + 40).unwrap_or(0), rd64(m, off + 48).unwrap_or(0));
    if name_len == 0 || name_len > 96 || !in_img(name, name_len) {
        return Err(LoadErr::Table("name"));
    }
    if ids_len > 64 || (ids_len > 0 && (ids % 2 != 0 || !in_img(ids, ids_len * 4))) {
        return Err(LoadErr::Table("ids"));
    }
    let no = (name - base) as usize;
    if core::str::from_utf8(&m[no..no + name_len as usize]).is_err() {
        return Err(LoadErr::Table("name"));
    }
    let v1 = core::mem::size_of::<UsbSoundApi>();
    if (abi == ABI_V1 && size != v1) || size < v1 {
        return Err(LoadErr::Table("size"));
    }
    if rd32(m, off + 56) != Some(0) || rd64(m, off + 64) != Some(0) || rd64(m, off + 72) != Some(0) {
        return Err(LoadErr::Table("bar"));
    }
    for i in 0..USB_SOUND_FNS {
        let f = rd64(m, off + USB_SOUND_FN_OFF + 8 * i).unwrap_or(0);
        if !in_img(f, 1) {
            return Err(LoadErr::Table("fn"));
        }
    }
    Ok(abi)
}

/// .DRV 바이트 `img` 를 `mem` 에 펼쳐 진입점을 부르고 USB 오디오 표를 확인한다.
///
/// # Safety
/// [`crate::sound::load_sound`] 와 같다 (`mem` 은 실행할 수 있는 메모리, 지문을 확인한 드라이버).
pub unsafe fn load_usb_sound(img: &[u8], mem: &'static mut [u8]) -> Result<LoadedUsbSound, LoadErr> {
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
    let abi = check_usb_sound_table(now, base, off)?;
    // SAFETY: 위에서 자리·크기·모든 함수 칸이 이미지 안인 것을 확인한 표 (이미지는 풀지 않는다).
    let api: &'static UsbSoundApi = unsafe { &*(t as *const UsbSoundApi) };
    // SAFETY: 이름·장치 표가 이미지 안임을 위에서 확인 (장치 표가 비면 빈 조각)
    let (name, ids) = unsafe {
        let ids: &'static [PciId] = if api.ids_len == 0 { &[] } else { core::slice::from_raw_parts(api.ids, api.ids_len) };
        (core::str::from_utf8_unchecked(core::slice::from_raw_parts(api.name, api.name_len)), ids)
    };
    Ok(LoadedUsbSound { api, base: base as usize, image_size: info.image_size, abi, name, ids, relocs })
}

// ---------------------------------------------------------------- 호스트 다리

struct Cur {
    io: *mut (dyn UsbCtl + 'static),
    n: u32,
    start_ms: u32,
    over: bool,
    /// 허락하지 않아 막은 요청 수
    denied: u32,
}

/// 호스트 함수들이 되돌려 받는 상자 (`ctx` 가 이것을 가리킨다)
pub struct Bridge {
    cur: Cell<Option<Cur>>,
    fatal: Cell<bool>,
    /// 마지막 부름의 (보낸 제어 전송 수, 예산 넘음, 막은 수)
    last: Cell<(u32, bool, u32)>,
}

// SAFETY: 부팅 열거(메인 코어)와 소리 시작·끝·음 끄기(IO 코어)는 겹치지 않는다 (이 모듈의 약속: 한 번에 한 코어, 한 번에 한 부름).
unsafe impl Sync for Bridge {}

/// 요청을 허락하는가: 오디오 클래스 요청(인터페이스·끝점 대상)과 표준 SET_INTERFACE 뿐. 장치 설명·SET_CONFIGURATION·제조사 요청은 막는다.
pub const fn ctl_allowed(req_type: u8, req: u8, len: u16) -> bool {
    if len as usize > MAX_CTL_LEN {
        return false;
    }
    let class_req = req_type & 0x60 == 0x20 && matches!(req_type & 0x1F, 1 | 2);
    let set_interface = req_type == 0x01 && req == 11;
    class_req || set_interface
}

fn bridge<'a>(c: Ctx) -> &'a Bridge {
    // SAFETY: `UsbSoundBlock::open` 이 건 주소 — 블록이 살아 있는 동안 같은 자리
    unsafe { &*(c as *const Bridge) }
}

extern "efiapi" fn h_ctl(c: Ctx, req_type: u8, req: u8, value: u16, index: u16, buf: *mut u8, len: u16, timeout_ms: u32) -> i32 {
    let b = bridge(c);
    let Some(mut cur) = b.cur.take() else { return CTL_BUDGET };
    let r = if cur.over {
        CTL_BUDGET
    } else if !ctl_allowed(req_type, req, len) || (len > 0 && buf.is_null()) {
        cur.denied += 1;
        CTL_FORBIDDEN
    } else {
        // SAFETY: `call` 이 건 손잡이 (이 부름이 끝나기 전에 거둔다)
        let io = unsafe { &mut *cur.io };
        if cur.n >= MAX_CTL || io.ms().wrapping_sub(cur.start_ms) > MAX_WALL_MS {
            cur.over = true;
            CTL_BUDGET
        } else {
            cur.n += 1;
            // SAFETY: 블록이 준 읽고 쓸 수 있는 `len` 바이트 (널이면 길이 0)
            let data: &mut [u8] = if len == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(buf, usize::from(len)) } };
            io.ctl(req_type, req, value, index, data, timeout_ms.min(drvabi::usbsound::CTL_TIMEOUT_MS))
        }
    };
    b.cur.set(Some(cur));
    r
}

extern "efiapi" fn h_ms(c: Ctx) -> u32 {
    let b = bridge(c);
    let Some(cur) = b.cur.take() else { return 0 };
    // SAFETY: `call` 이 건 손잡이
    let v = unsafe { &mut *cur.io }.ms();
    b.cur.set(Some(cur));
    v
}

extern "efiapi" fn h_log(_c: Ctx, _p: *const u8, _len: usize) {}

extern "efiapi" fn h_fatal(c: Ctx, _p: *const u8, _len: usize) {
    bridge(c).fatal.set(true);
}

/// 올린 USB 오디오 블록 하나. `open` 뒤에는 **자리가 바뀌면 안 된다** (블록이 호스트 표 주소를 기억한다) — 부르는 쪽은 `'static` 자리에 둔다.
pub struct UsbSoundBlock {
    api: &'static UsbSoundApi,
    host: UsbSoundHost,
    bridge: Bridge,
}

// SAFETY: 위 `Bridge` 와 같은 약속. 표는 이미지 안 상수.
unsafe impl Sync for UsbSoundBlock {}

impl UsbSoundBlock {
    pub fn new(api: &'static UsbSoundApi) -> Self {
        Self {
            api,
            host: UsbSoundHost {
                magic: HOST_MAGIC,
                abi_version: ABI_V1,
                size: core::mem::size_of::<UsbSoundHost>() as u32,
                _pad: 0,
                ctx: core::ptr::null_mut(),
                ctl: h_ctl,
                ms: h_ms,
                log: h_log,
                fatal: h_fatal,
                reserved: [0; 16],
            },
            bridge: Bridge { cur: Cell::new(None), fatal: Cell::new(false), last: Cell::new((0, false, 0)) },
        }
    }

    /// 블록에게 호스트 표·자료 파일을 건넨다 (장치는 아직 안 만짐). 자리가 `'static` 이어야 한다.
    pub fn open(&'static mut self, files: &DrvFiles) -> Result<&'static UsbSoundBlock, i32> {
        self.host.ctx = &self.bridge as *const Bridge as Ctx;
        let r = (self.api.open)(&self.host, files);
        if r != 0 {
            return Err(r);
        }
        Ok(self)
    }

    pub fn api(&self) -> &'static UsbSoundApi {
        self.api
    }

    /// 블록 안에서 패닉이 났었나 (그 뒤로는 안 부른다)
    pub fn is_dead(&self) -> bool {
        self.bridge.fatal.get()
    }

    /// 마지막 부름의 (보낸 제어 전송 수, 예산 넘음, 막은 요청 수)
    pub fn last(&self) -> (u32, bool, u32) {
        self.bridge.last.get()
    }

    /// 한 번 부르기: 예산을 걸고 `f` 를 부른 뒤 거둔다. 돌려주는 값 = (`f` 의 값, 예산을 넘겼나)
    fn call<R>(&self, io: &mut dyn UsbCtl, f: impl FnOnce() -> R) -> (R, bool) {
        // SAFETY: 이 부름이 끝나기 전에 아래에서 거둔다 — `io` 보다 오래 남지 않는다 (수명 지우기)
        let p: *mut (dyn UsbCtl + 'static) = unsafe { core::mem::transmute::<*mut dyn UsbCtl, *mut (dyn UsbCtl + 'static)>(io as *mut dyn UsbCtl) };
        let start_ms = io.ms();
        self.bridge.cur.set(Some(Cur { io: p, n: 0, start_ms, over: false, denied: 0 }));
        let r = f();
        let cur = self.bridge.cur.take();
        let (n, over, denied) = cur.map_or((0, true, 0), |c| (c.n, c.over, c.denied));
        self.bridge.last.set((n, over, denied));
        (r, over)
    }

    fn plan(&self, dev: &UsbDevInfo, cfg: &[u8], io: &mut dyn UsbCtl, out: &mut UsbSoundPlan) -> BlockResult {
        if self.is_dead() {
            return BlockResult::Failed;
        }
        let mut p = UsbSoundPlan::default();
        let (r, over) = self.call(io, || (self.api.plan)(dev, cfg.as_ptr(), cfg.len(), &mut p));
        if self.is_dead() || over {
            return BlockResult::Failed;
        }
        match r {
            PLAN_OK => {
                *out = p;
                BlockResult::Done
            }
            PLAN_NOT_MINE => BlockResult::NotMine,
            _ => BlockResult::Failed,
        }
    }

    fn start(&self, p: &UsbSoundPlan, io: &mut dyn UsbCtl) -> Option<u32> {
        if self.is_dead() {
            return None;
        }
        let (r, over) = self.call(io, || (self.api.start)(p));
        (!self.is_dead() && !over && r >= 1 && r <= i64::from(u32::MAX)).then_some(r as u32)
    }

    fn stop(&self, p: &UsbSoundPlan, io: &mut dyn UsbCtl) -> bool {
        if self.is_dead() {
            return false;
        }
        let (r, over) = self.call(io, || (self.api.stop)(p));
        !self.is_dead() && !over && r == 0
    }

    fn mute(&self, p: &UsbSoundPlan, on: bool, io: &mut dyn UsbCtl) -> Option<bool> {
        if self.is_dead() {
            return None;
        }
        let (r, over) = self.call(io, || (self.api.mute)(p, u32::from(on)));
        if self.is_dead() || over || !(0..=1).contains(&r) { None } else { Some(r == 1) }
    }
}

/// 한 PC 에서 같이 올려 둘 USB 오디오 블록 수
pub const SET_MAX: usize = 4;

/// 묶음의 한 칸: 올린 블록과 그 `Ids=`
#[derive(Clone, Copy)]
pub struct SetEntry {
    pub ids: UsbMatch,
    pub block: &'static UsbSoundBlock,
}

/// 결과 세는 칸 (PC 기억에 적을 근거 — 다른 코어가 읽으므로 원자값)
#[derive(Default)]
pub struct Tally {
    /// 블록이 계획을 줘서 쓰는 중인 장치 수 / 블록이 실패해 내장 해석으로 간 수
    pub plan_ok: AtomicU32,
    pub plan_fail: AtomicU32,
    /// 블록 시작 순서 성공·실패 (실패하면 내장 시작 순서로)
    pub start_ok: AtomicU32,
    pub start_fail: AtomicU32,
    /// 계획 검사(`plan_sane`)에서 거부된 수 (호스트가 세어 준다)
    pub plan_refused: AtomicU32,
}

/// USB 오디오 블록 여럿을 `io-usb` 갈고리 하나로 묶는다 (칸은 만든 뒤 바뀌지 않는다).
pub struct UsbSoundSet {
    entries: [Option<SetEntry>; SET_MAX],
    n: usize,
    guard: Option<&'static dyn TryGuard>,
    /// 부팅 열거 중인가 — 이 동안의 `plan` 만 "시도 중" 표시·감시 타이머 안에서 부른다 (IO 코어에서는 펌웨어를 부르지 않는다)
    boot: core::sync::atomic::AtomicBool,
    pub tally: Tally,
}

// SAFETY: 칸은 만든 뒤 바뀌지 않고, 블록 상자는 한 번에 한 부름만 받는다.
unsafe impl Sync for UsbSoundSet {}

impl UsbSoundSet {
    pub fn new(guard: Option<&'static dyn TryGuard>) -> Self {
        Self { entries: [None; SET_MAX], n: 0, guard, boot: core::sync::atomic::AtomicBool::new(true), tally: Tally::default() }
    }

    /// 블록을 더한다 (칸 번호, 가득 차면 `None`)
    pub fn push(&mut self, ids: UsbMatch, block: &'static UsbSoundBlock) -> Option<usize> {
        let slot = self.entries.get_mut(self.n)?;
        *slot = Some(SetEntry { ids, block });
        self.n += 1;
        Some(self.n - 1)
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// 부팅 열거가 끝났다 (이 뒤의 `plan` 은 표시·감시 타이머 없이 — 핫플러그는 IO 코어에서 불릴 수 있다)
    pub fn boot_done(&self) {
        self.boot.store(false, Ordering::Release);
    }

    fn slot_of(&self, p: &UsbSoundPlan) -> Option<&'static UsbSoundBlock> {
        let i = (p.host_tag as usize).checked_sub(1)?;
        self.entries.get(i)?.as_ref().map(|e| e.block)
    }

    /// 호스트(`io-usb`)가 계획 검사에서 거부했다고 알린다 (기록용)
    fn note_refused_inner(&self) {
        self.tally.plan_refused.fetch_add(1, Ordering::Relaxed);
        self.tally.plan_fail.fetch_add(1, Ordering::Relaxed);
    }
}

impl UsbSoundHook for UsbSoundSet {
    fn plan(&self, dev: &UsbDevInfo, cfg: &[u8], io: &mut dyn UsbCtl, out: &mut UsbSoundPlan) -> BlockResult {
        for (i, e) in self.entries[..self.n].iter().enumerate() {
            let Some(e) = e else { continue };
            if e.ids.matches(dev.vid, dev.pid, cfg).is_none() {
                continue; // 이 장치 것이 아님 — 블록 코드는 부르지 않는다
            }
            let guarded = self.boot.load(Ordering::Acquire);
            if guarded && let Some(g) = self.guard {
                g.enter();
            }
            let r = e.block.plan(dev, cfg, io, out);
            if guarded && let Some(g) = self.guard {
                g.leave();
            }
            match r {
                BlockResult::Done => {
                    out.host_tag = i as u32 + 1;
                    self.tally.plan_ok.fetch_add(1, Ordering::Relaxed);
                    return BlockResult::Done;
                }
                BlockResult::Failed => {
                    self.tally.plan_fail.fetch_add(1, Ordering::Relaxed);
                    return BlockResult::Failed;
                }
                BlockResult::NotMine => {}
            }
        }
        BlockResult::NotMine
    }

    fn start(&self, plan: &UsbSoundPlan, io: &mut dyn UsbCtl) -> Option<u32> {
        let r = self.slot_of(plan)?.start(plan, io);
        let t = if r.is_some() { &self.tally.start_ok } else { &self.tally.start_fail };
        t.fetch_add(1, Ordering::Relaxed);
        r
    }

    fn stop(&self, plan: &UsbSoundPlan, io: &mut dyn UsbCtl) -> bool {
        self.slot_of(plan).is_some_and(|b| b.stop(plan, io))
    }

    fn refused(&self) {
        self.note_refused_inner();
    }

    fn mute(&self, plan: &UsbSoundPlan, on: bool, io: &mut dyn UsbCtl) -> Option<bool> {
        self.slot_of(plan)?.mute(plan, on, io)
    }
}

// 기록용 값 (`CTL_DEV_BASE` 를 시험에서 쓴다)
const _: i32 = CTL_DEV_BASE;


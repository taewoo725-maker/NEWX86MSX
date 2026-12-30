// made in Kim.T.W. 수정일 : 2026-12-30
//! 소리·터치패드·기종·유선랜 블록이 같이 쓰는 부팅 쪽 일 (메인 코어, USB 를 넘겨받기 전 `BootVol` 로 — 무선랜 `wifi_block` 과 같은 길).
//!
//! - [`dirs`]·[`read_ini`] — `DRV\<종류>\` 아래 블록 폴더와 그 `BLOCK.INI` 만 읽는다 (다른 종류 폴더는 보지 않는다).
//! - [`prepare`] — 폴더 하나에서 쓸 `.DRV`(첫째 + 대신 쓸 것)와 자료 파일을 고르고 지문을 확인한다 (PC 기억 `PCMEM.INI`·"시도 중"·"안 되는 파일" 표를 같이 봄).
//! - [`Guard`] — "시도 중" 표시(UEFI 변수 `X86MsxDrvTry`)를 걸고 빼는 쪽. 부팅 중 메인 코어에서만 쓴다.
//! - [`register`]·[`mark`]·[`tick`] — 결과(됨/안 됨)를 `PCMEM.INI` 에 **기다리지 않고**(IO 코어 파일 서비스) 적는다. 종류마다 한 칸.
//!
//! 블록 폴더가 없으면 아무것도 하지 않는다 — 지금과 똑같이 붙박이 코드만 쓴다.

#![allow(unsafe_code)] // 남는 unsafe: 부팅 때 한 번 놓은 자리·토큰을 메인 코어가 다시 빌리는 일

use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU64, Ordering};

use drvabi::{DrvFiles, FileRef, MAX_FILES};
use drvmgr::boot::{self, Env, Picked};
use drvmgr::choose::Facts;
use drvmgr::fp::{self, Hex8};
use drvmgr::ini::{self, BlockIni, Name};
use drvmgr::marker::{self, Mark};
use drvmgr::mem::{self, Kind, Rec};
use hal::BspToken;

use super::{MAX_BLOCKS, MAX_PRESENT, Reader, list};
use crate::bootlog;
use crate::bootvol::BootVol;

macro_rules! note {
    ($($a:tt)*) => { bootlog::diag_note(format_args!($($a)*)) };
}

/// 부팅 한 번에 한 번만 (기종을 바꿔 다시 켠 것은 처음 고른 블록을 그대로 쓴다)
pub(super) static DONE: AtomicBool = AtomicBool::new(false);

/// 이 PC 의 TSC 초당 틱 (기종 블록의 ms·기다림용 — 부팅 때 한 번)
pub(super) static TSC_HZ: AtomicU64 = AtomicU64::new(0);

/// `DRV\<종류>\` 아래 블록 폴더 이름들
pub(super) fn dirs(t: &BspToken, v: &BootVol, class: u32) -> ([Name; MAX_BLOCKS], usize) {
    let mut out = [Name::EMPTY; MAX_BLOCKS];
    let mut n = 0;
    let Some(folder) = drvabi::class_folder(class) else { return (out, 0) };
    let mut path = [0u8; 24];
    let p = ["DRV\\", folder];
    let mut k = 0;
    for s in p {
        path[k..k + s.len()].copy_from_slice(s.as_bytes());
        k += s.len();
    }
    let Ok(dir) = core::str::from_utf8(&path[..k]) else { return (out, 0) };
    list(t, v, dir, &mut |nm, is_dir| {
        if is_dir && let Some(d) = Name::new(nm) {
            out[n] = d;
            n += 1;
        }
        n < MAX_BLOCKS
    });
    (out, n)
}

/// 블록 폴더의 `BLOCK.INI` (글, 해석). 종류가 다르거나 읽을 수 없으면 `None` (까닭은 기록 줄로)
pub(super) fn read_ini(t: &BspToken, v: &BootVol, class: u32, d: Name) -> Option<(&'static [u8], BlockIni)> {
    let mut r = Reader { t, v, class, block: d };
    let Some(text) = r.read("BLOCK.INI", 16 * 1024) else {
        note!("DRVM.ini block={} res=fail why=no_block_ini", d);
        return None;
    };
    let Some(b) = ini::parse(text) else {
        note!("DRVM.ini block={} res=fail why=parse", d);
        return None;
    };
    if b.ids_ignored > 0 {
        note!("DRVM.ini block={} ids_ignored={} (unknown Ids= form)", d, b.ids_ignored);
    }
    if b.class != class {
        note!("DRVM.ini block={} res=fail why=class (Class= is not {})", d, drvabi::class_folder(class).unwrap_or("?"));
        return None;
    }
    Some((text, b))
}

/// `BlockIni` 를 움직이지 않는 메모리에 둔다
pub(super) fn leak<T>(t: &BspToken, v: T) -> Option<&'static mut T> {
    let m = hal::uefi::alloc_pages(t, core::mem::size_of::<T>().max(1), false)?;
    hal::place::place(m, v).ok()
}

/// 고른 블록 폴더 하나 (파일은 지문 확인을 마친 것)
pub(super) struct Prep {
    pub block: Name,
    pub picked: [Option<Picked>; 2],
    pub files: DrvFiles,
    pub pc: [u8; 8],
    pub chip: (u16, u16),
}

/// 지난 부팅에 켜다가 멈췄나 (시도 중 표시가 남아 있음) → 그 파일을 "이 PC 에서 안 되는 파일" 로 (무선랜 `wifi_block` 4 단계와 같다)
pub(super) fn absorb_leftover_try(t: &BspToken) {
    let mut tv = [0u8; marker::ENTRY];
    if let Some(n) = hal::uefi::nv::var_get(t, marker::TRY_VAR, &mut tv)
        && let Some(m) = Mark::from(&tv[..n])
    {
        note!("DRVM.marker left_over=1 class={} chip={:04x}:{:04x} sha8={:02x?} (last boot hung while starting it) -> failed_on_this_pc", m.class, m.chip.0, m.chip.1, m.sha8);
        let mut cur = [0u8; marker::ENTRY * marker::MAX_BAD];
        let k = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut cur).unwrap_or(0);
        let mut out = [0u8; marker::ENTRY * marker::MAX_BAD];
        let w = marker::bad_add(&cur[..k], &m, &mut out);
        let _ = hal::uefi::nv::var_set(t, marker::BAD_VAR, &out[..w]);
        let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &[]);
    }
}

/// 블록 폴더 `block` 에서 쓸 `.DRV` 와 자료 파일을 고른다. `chip`·`sub` 는 PC 지문·기억의 열쇠 (PCI 장치가 없는 종류는 `(0, 0)`).
/// 못 고르면 `None` — 붙박이 코드가 그대로 맡는다.
pub(super) fn prepare(t: &BspToken, v: &BootVol, class: u32, block: Name, bi: &'static BlockIni, chip: (u16, u16), sub: (u16, u16)) -> Option<Prep> {
    let mut env = Reader { t, v, class, block };
    // 폴더에 실제로 있는 .DRV (목록을 못 얻으면 BLOCK.INI 에 적힌 것을 있다고 봄 — 읽을 때 없으면 건너뜀)
    let mut present = [Name::EMPTY; MAX_PRESENT];
    let mut np = 0;
    let mut pb = [0u8; 128];
    if let Some(dir) = drvmgr::block_path(&mut pb, class, block.as_str(), "").and_then(|n| core::str::from_utf8(&pb[..n]).ok()) {
        list(t, v, dir, &mut |nm, is_dir| {
            if !is_dir && ini::drv_name_version(nm).is_some() && let Some(n) = Name::new(nm) {
                present[np] = n;
                np += 1;
            }
            np < MAX_PRESENT
        });
    }
    if np == 0 {
        for d in bi.drvs().iter().take(MAX_PRESENT) {
            present[np] = d.file;
            np += 1;
        }
    }
    let uuid = hal::uefi::smbios_structs(t).and_then(fp::smbios_uuid);
    let pc = fp::pc_fingerprint(uuid, chip.0, chip.1, sub.0, sub.1);
    let memtext: &'static [u8] = env.read(mem::FILE, mem::MAX_BYTES).unwrap_or(&[]);
    let good = mem::good_for(memtext, pc, chip);
    note!("DRVM.pc class={} fp={} uuid={} pcmem={}B remembered={}", class, Hex8(pc), u8::from(uuid.is_some()), memtext.len(), good.map_or(Name::EMPTY, |g| g.0));
    absorb_leftover_try(t);
    let mut bad = [0u8; marker::ENTRY * marker::MAX_BAD];
    let nbad = hal::uefi::nv::var_get(t, marker::BAD_VAR, &mut bad).unwrap_or(0);
    let bad = &bad[..nbad];
    let failed = |s: &[u8; 32]| marker::bad_has(bad, class, chip, s) || mem::failed(memtext, pc, chip, s);
    let facts = Facts { ini: bi, present: &present[..np], good, test_first: false };
    let mut picked: [Option<Picked>; 2] = [None, None];
    if boot::pick(&facts, &failed, &mut env, &mut picked) == 0 {
        note!("DRVM.pick class={} block={} res=none (no usable .DRV) -> built-in", class, block);
        return None;
    }
    // 붙박이 코드가 늘 받치는 종류(소리·터치패드·기종·유선랜)는 "이 PC 에서 안 된다고 적힌" 파일을 마지막 수단으로도 다시 쓰지 않는다 (무선랜은 블록이 유일한 길일 수 있어 다시 써 본다)
    if class != drvabi::CLASS_WIFI {
        for s in picked.iter_mut() {
            if s.as_ref().is_some_and(|p| p.cand.why == drvmgr::choose::Why::LastResort) {
                note!("DRVM.skip class={} file={} why=failed_on_this_pc (built-in serves)", class, s.as_ref().map_or(Name::EMPTY, |p| p.cand.file));
                *s = None;
            }
        }
        if picked.iter().all(Option::is_none) {
            return None;
        }
    }
    let mut data = [&[][..]; MAX_FILES];
    let Some(nf) = boot::read_data_for(bi, Some(chip), &mut env, &mut data) else {
        note!("DRVM.data class={} block={} res=fail -> block not used, built-in", class, block);
        return None;
    };
    let mut files = DrvFiles { count: nf as u32, _pad: 0, files: [FileRef { ptr: core::ptr::null(), len: 0 }; MAX_FILES] };
    for (f, d) in files.files.iter_mut().zip(&data[..nf]) {
        *f = FileRef { ptr: d.as_ptr(), len: d.len() };
    }
    Some(Prep { block, picked, files, pc, chip })
}

/// 실행 메모리를 잡아 준다 (이미지 크기만큼)
pub(super) fn code_mem(t: &BspToken, img: &[u8], file: Name) -> Option<&'static mut [u8]> {
    let info = match drvmgr::pe::parse(img) {
        Ok(i) => i,
        Err(e) => {
            note!("DRVM.load file={} res=fail why={}", file, drvmgr::load::LoadErr::Pe(e).word());
            return None;
        }
    };
    let m = hal::uefi::alloc_code_pages(t, info.image_size);
    if m.is_none() {
        note!("DRVM.load file={} res=fail why=memory", file);
    }
    m
}

// ---------------------------------------------------------------- "시도 중" 표시
/// 부팅 중 메인 코어에서만 쓰는 표시 걸이 (`drvmgr::sound::TryGuard` 를 이것으로 구현). 표시 한 칸 = [`Mark`] 16 바이트.
pub(super) struct Guard {
    t: AtomicPtr<BspToken>,
    lo: AtomicU64,
    hi: AtomicU64,
}

impl Guard {
    pub(super) const fn new() -> Self {
        Self { t: AtomicPtr::new(core::ptr::null_mut()), lo: AtomicU64::new(0), hi: AtomicU64::new(0) }
    }
    /// 이 파일을 시도할 때 걸 표시를 정한다 (`t` 는 부팅 토큰 — 메인 루프가 도는 동안 산다)
    pub(super) fn arm(&self, t: &BspToken, class: u32, chip: (u16, u16), sha: &[u8; 32]) {
        let b = Mark::new(class, chip, sha).bytes();
        self.lo.store(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]), Ordering::Relaxed);
        self.hi.store(u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]), Ordering::Relaxed);
        self.t.store(core::ptr::from_ref(t).cast_mut(), Ordering::Release);
    }
    /// 이미 건 표시(`arm`) 의 내용만 다른 파일로 바꾼다 (토큰은 그대로)
    pub(super) fn retarget(&self, class: u32, chip: (u16, u16), sha: &[u8; 32]) {
        let b = Mark::new(class, chip, sha).bytes();
        self.lo.store(u64::from_le_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]), Ordering::Relaxed);
        self.hi.store(u64::from_le_bytes([b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]]), Ordering::Relaxed);
    }
    /// 펌웨어 감시 타이머를 건다 (`secs` 초 안에 [`Self::watchdog_off`] 하지 않으면 PC 가 다시 시작됨 — 켜다 멈춘 블록을 다음 부팅이 건너뛰게)
    pub(super) fn watchdog_on(&self, secs: usize) {
        // SAFETY: 위 `begin` 과 같다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            hal::uefi::watchdog_arm(t, secs);
        }
    }
    pub(super) fn watchdog_off(&self) {
        // SAFETY: 위 `begin` 과 같다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            hal::uefi::watchdog_off(t);
        }
    }
    pub(super) fn disarm(&self) {
        self.t.store(core::ptr::null_mut(), Ordering::Release);
    }
    pub(super) fn begin(&self) {
        // SAFETY: `arm` 이 건 부팅 토큰 — 메인 루프(토큰 주인)가 도는 동안 산다. 널이면 아무것도 안 한다. 메인 코어만 부른다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            let mut b = [0u8; marker::ENTRY];
            b[..8].copy_from_slice(&self.lo.load(Ordering::Relaxed).to_le_bytes());
            b[8..].copy_from_slice(&self.hi.load(Ordering::Relaxed).to_le_bytes());
            let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &b);
        }
    }
    pub(super) fn end(&self) {
        // SAFETY: 위 `begin` 과 같다.
        if let Some(t) = unsafe { self.t.load(Ordering::Acquire).as_ref() } {
            let _ = hal::uefi::nv::var_set(t, marker::TRY_VAR, &[]);
        }
    }
}

impl drvmgr::sound::TryGuard for Guard {
    fn enter(&self) {
        self.begin();
    }
    fn leave(&self) {
        self.end();
    }
}

// ---------------------------------------------------------------- 결과 기억 (`PCMEM.INI`)
struct CMemo {
    block: Name,
    file: Name,
    sha: [u8; 32],
    pc: [u8; 8],
    chip: (u16, u16),
    text: [u8; mem::MAX_BYTES],
    len: usize,
    dirty: bool,
    /// 결과를 이미 적었다 (한 부팅에 한 번)
    done: bool,
}

/// 칸 번호 = 종류 번호, 맨 끝 칸(`USB_SLOT`)은 SOUND 의 USB 오디오 블록 몫 (HDA 소리 블록과 기억 자리가 따로)
const NCLASS: usize = 7;
pub(super) const USB_SLOT: u32 = 6;
static MEMOS: [AtomicPtr<CMemo>; NCLASS] = [const { AtomicPtr::new(core::ptr::null_mut()) }; NCLASS];

/// 이 종류의 결과를 기억할 자리를 만든다 (부팅 때 한 번, `p.picked[0]` 이 지금 쓰려는 파일)
pub(super) fn register(t: &BspToken, v: &BootVol, class: u32, p: &Prep, file: Name, sha: [u8; 32]) {
    if let Some(r) = memo_new(t, v, class, p, file, sha) {
        select(class, r);
    }
}

/// 이 종류의 기억 자리를 하나 만들어 돌려준다 (아직 고르지 않음 — 후보가 여럿이고 어느 것을 쓸지 나중에 정해질 때, [`select`] 로 건다)
pub(super) fn memo_new(t: &BspToken, v: &BootVol, class: u32, p: &Prep, file: Name, sha: [u8; 32]) -> Option<*mut ()> {
    let mut env = Reader { t, v, class, block: p.block };
    let memtext: &[u8] = env.read(mem::FILE, mem::MAX_BYTES).unwrap_or(&[]);
    let mut m = CMemo { block: p.block, file, sha, pc: p.pc, chip: p.chip, text: [0; mem::MAX_BYTES], len: 0, dirty: false, done: false };
    let l = memtext.len().min(m.text.len());
    m.text[..l].copy_from_slice(&memtext[..l]);
    m.len = l;
    // 같은 블록의 앞 후보가 남겼으나 아직 USB 에 안 쓴 기록("안 되는 파일")을 이어받는다 — 버리면 다음 부팅에도 안 되는 것부터 해 봄
    // SAFETY: `leak` 이 놓은 'static 값(풀지 않음), 메인 코어 부팅 중에만
    #[allow(unsafe_code)]
    let old = MEMOS.get(class as usize).and_then(|s| unsafe { s.load(Ordering::Acquire).as_ref() });
    if let Some(o) = old.filter(|o| o.dirty && o.block == p.block) {
        (m.text, m.len, m.dirty) = (o.text, o.len, true);
    }
    leak(t, m).map(|r| core::ptr::from_mut(r).cast::<()>())
}

/// [`memo_new`] 가 만든 자리를 이 종류의 결과 자리로 건다 (메인 코어, 부팅 중)
pub(super) fn select(class: u32, memo: *mut ()) {
    if let Some(slot) = MEMOS.get(class as usize) {
        slot.store(memo.cast::<CMemo>(), Ordering::Release);
    }
}

/// 이 종류의 결과를 기록해 둔다 (메인 코어, 한 부팅에 첫 결과만). `good` 이 아니면 `why` 한 낱말과 함께 "안 되는 파일" 로 남긴다.
// 남는 unsafe: 부팅 때 한 번 놓은 기억(`MEMOS`)을 메인 고리가 다시 빌리는 곳 — 메인 코어만 만진다
#[allow(unsafe_code)]
pub(super) fn mark(class: u32, good: bool, why: &str) {
    let Some(slot) = MEMOS.get(class as usize) else { return };
    // SAFETY: `register` 가 `place` 로 놓은 'static 값(풀지 않음). 메인 코어만 부른다
    let Some(m) = (unsafe { slot.load(Ordering::Acquire).as_mut() }) else { return };
    if m.done {
        return;
    }
    m.done = true;
    let rec = Rec { kind: if good { Kind::Good } else { Kind::Fail }, pc: m.pc, chip: m.chip, file: m.file.as_str(), sha: m.sha, why: if good { "" } else { why } };
    let mut out = [0u8; mem::MAX_BYTES];
    if let Some(n) = mem::update(&m.text[..m.len], &rec, &mut out) {
        m.text[..n].copy_from_slice(&out[..n]);
        m.len = n;
        m.dirty = true;
        note!("DRVM.result class={} file={} res={} {}", class, m.file, if good { "good" } else { "fail" }, if good { "" } else { why });
    }
}

/// 메인 고리 (프레임마다, 기다리지 않음): 새로 생긴 결과를 `PCMEM.INI` 로 IO 코어 파일 서비스에 맡긴다. 바쁘면 다음 프레임에 다시.
// 남는 unsafe: 위 `mark` 와 같다
#[allow(unsafe_code)]
pub(super) fn tick(st: &mut io_boot::Storage) {
    for (idx, slot) in MEMOS.iter().enumerate() {
        let class = if idx == USB_SLOT as usize { drvabi::CLASS_SOUND as usize } else { idx };
        // SAFETY: 위 `mark` 와 같다 (메인 코어만)
        let Some(m) = (unsafe { slot.load(Ordering::Acquire).as_mut() }) else { continue };
        if !m.dirty || !st.stick_present() {
            continue;
        }
        let mut pb = [0u8; 128];
        let Some(n) = drvmgr::block_path(&mut pb, class as u32, m.block.as_str(), mem::FILE) else { continue };
        for c in &mut pb[..n] {
            if *c == b'\\' {
                *c = b'/';
            }
        }
        let Ok(path) = core::str::from_utf8(&pb[..n]) else { continue };
        io_boot::allow_writes();
        if st.client().save(shell::doneroute::DRVM_TAG, path, &m.text[..m.len]).is_ok() {
            m.dirty = false;
            note!("DRVM.mem write {} bytes={}", path, m.len);
        }
    }
}

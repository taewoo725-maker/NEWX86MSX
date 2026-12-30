// made in Kim.T.W. 수정일 : 2026-12-30
//! 펌웨어 파일 시스템(`EFI_SIMPLE_FILE_SYSTEM`) 볼륨 여러 개 — 목록·범위 읽기·크기·볼륨 이름 (A묶음 G4, 설계 문서 권장 순서 3).
//!
//! 9.0.23 C 판은 USB 를 펌웨어 스택(UsbIo·SimpleFS·BlockIo)으로만 다뤄서 EHCI·OHCI·UHCI·xHCI 어디서든 롬·디스크를 고르고 읽었다. 이 모듈은 같은 길:
//! 모든 SFS 손잡이를 모아 볼륨 목록을 만들고(부팅 장치 표시), 볼륨마다 폴더를 훑고 파일을 `SetPosition + Read` 로 범위 읽기 한다.
//! `uefi_file::BootVolume`(부팅 볼륨의 통째 읽기)과 따로 두었다 — 그 파일은 다른 작업이 같이 만진다. **읽기 전용**.

use super::{Guid, SUCCESS, Status, bus};
use crate::BspToken;
use core::cell::RefCell;
use core::ffi::c_void;
use core::sync::atomic::{AtomicBool, Ordering};

/// USB 늘리기가 끝난 뒤 켠다: 펌웨어 FAT 드라이버는 옛 FAT·폴더를 기억하고 있어, 이후 쓰기가 한 번이라도 나가면 새 파일 시스템 위에 옛 내용이 덮인다 (9.0.23 에서 실기로 발견).
/// 한 번 켜면 다시 시작할 때까지 이 길의 쓰기는 모두 "쓰기 보호"로 거절한다.
static WRITES_LOCKED: AtomicBool = AtomicBool::new(false);

/// 펌웨어 볼륨 쓰기를 모두 막는다 (되돌리지 않음)
pub fn lock_writes() {
    WRITES_LOCKED.store(true, Ordering::SeqCst);
}

/// 쓰기를 막아 두었는가
pub fn writes_locked() -> bool {
    WRITES_LOCKED.load(Ordering::SeqCst)
}

const SFS_GUID: Guid = Guid(0x964e_5b22, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const FILE_INFO_GUID: Guid = Guid(0x0957_6e92, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const FS_INFO_GUID: Guid = Guid(0x0957_6e93, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

#[repr(C)]
struct Sfs {
    revision: u64,
    open_volume: extern "efiapi" fn(this: *mut Sfs, root: *mut *mut FileProto) -> Status,
}

#[repr(C)]
struct FileProto {
    revision: u64,
    open: extern "efiapi" fn(this: *mut FileProto, new: *mut *mut FileProto, name: *const u16, mode: u64, attr: u64) -> Status,
    close: extern "efiapi" fn(this: *mut FileProto) -> Status,
    delete: extern "efiapi" fn(this: *mut FileProto) -> Status,
    read: extern "efiapi" fn(this: *mut FileProto, size: *mut usize, buf: *mut c_void) -> Status,
    write: extern "efiapi" fn(this: *mut FileProto, size: *mut usize, buf: *const c_void) -> Status,
    get_position: *const c_void,
    set_position: extern "efiapi" fn(this: *mut FileProto, pos: u64) -> Status,
    get_info: extern "efiapi" fn(this: *mut FileProto, ty: *const Guid, size: *mut usize, buf: *mut c_void) -> Status,
    set_info: extern "efiapi" fn(this: *mut FileProto, ty: *const Guid, size: usize, buf: *const c_void) -> Status,
    flush: extern "efiapi" fn(this: *mut FileProto) -> Status,
}

const MODE_READ: u64 = 1;
const MODE_WRITE: u64 = 2;
const MODE_CREATE: u64 = 1 << 63;
const ATTR_DIRECTORY: u64 = 0x10;

/// 쓰기 실패의 종류 (펌웨어 상태 값을 사람이 구분할 수 있게). `Io(상태)` 는 그 밖의 펌웨어 오류.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteErr {
    /// 이름이 너무 길거나 UCS-2 로 못 씀
    Name,
    /// 파일·폴더(또는 부모 폴더)가 없음
    NotFound,
    /// 볼륨에 빈 자리가 모자람(`VOLUME_FULL` 또는 미리 본 빈 용량 부족)
    Full,
    /// 볼륨·장치가 쓰기 보호(`WRITE_PROTECTED`)
    ReadOnly,
    /// 접근 거부(`ACCESS_DENIED`)
    Denied,
    /// 펌웨어 파일 시스템이 그 일을 못 함(`UNSUPPORTED` — 예: exFAT 를 못 쓰는 펌웨어)
    Unsupported,
    /// 폴더 자리에 파일(또는 반대)
    WrongKind,
    /// 쓴 뒤 다시 읽어 보니 크기나 내용이 다름
    Verify,
    /// 그 밖의 펌웨어 오류 (상태 값)
    Io(Status),
}

impl WriteErr {
    /// 펌웨어 상태 값 → 종류 (오류 비트를 뗀 번호로 판단)
    pub fn from_status(s: Status) -> Self {
        match s & 0xFFFF {
            3 => WriteErr::Unsupported,
            8 => WriteErr::ReadOnly,
            11 | 9 => WriteErr::Full,
            14 => WriteErr::NotFound,
            15 => WriteErr::Denied,
            _ => WriteErr::Io(s),
        }
    }
}

/// 파일을 한 번에 쓰는 조각 크기 (펌웨어 호출 하나가 너무 크지 않게)
const WRITE_CHUNK: usize = 64 << 10;
/// 이 크기 이하로 쓴 파일은 쓴 뒤 다시 읽어 내용을 비교한다
const VERIFY_MAX: usize = 4 << 20;

/// 볼륨 하나의 손잡이와 성격
#[derive(Clone, Copy)]
pub struct VolHandle {
    pub handle: *mut c_void,
    /// 이 프로그램이 실린(부팅) 장치
    pub boot: bool,
    /// 장치 경로에 USB 노드가 있음
    pub usb: bool,
}

/// 장치 경로에 USB 노드(종류 3, 하위 5·0x0F·0x10)가 있는가
fn path_has_usb(p: &[u8]) -> bool {
    let mut i = 0usize;
    while i + 4 <= p.len() {
        let (ty, sub, len) = (p[i], p[i + 1], usize::from(u16::from_le_bytes([p[i + 2], p[i + 3]])));
        if ty == 0x03 && matches!(sub, 0x05 | 0x0F | 0x10) {
            return true;
        }
        if len < 4 {
            break;
        }
        i += len;
    }
    false
}

/// 모든 SFS 볼륨의 손잡이를 `out` 에 채우고 개수를 돌려준다. 부팅 장치가 있으면 항상 맨 앞(`out[0]`).
pub fn volumes(t: &BspToken, out: &mut [VolHandle]) -> usize {
    let mut hs = [core::ptr::null_mut::<c_void>(); 32];
    let n = bus::handles_with(t, &SFS_GUID, &mut hs);
    let boot = super::file::boot_device_handle(t);
    let mut k = 0usize;
    let mut put = |h: *mut c_void, is_boot: bool, k: &mut usize| {
        if *k < out.len() {
            out[*k] = VolHandle { handle: h, boot: is_boot, usb: path_has_usb(bus::device_path(t, h)) };
            *k += 1;
        }
    };
    if let Some(b) = boot
        && hs[..n].contains(&b)
    {
        put(b, true, &mut k);
    }
    for &h in &hs[..n] {
        if Some(h) != boot {
            put(h, false, &mut k);
        }
    }
    k
}

/// 이 손잡이에 펌웨어 파일 시스템이 붙어 있는가(없으면 BlockIo 로 직접 읽어 볼 후보)
pub fn has_sfs(t: &BspToken, h: *mut c_void) -> bool {
    !super::handle_protocol(t, h, &SFS_GUID).is_null()
}

/// 열어 둔 파일 하나(연속으로 읽을 때 다시 안 열려고)
struct Cache {
    name: [u16; 160],
    len: usize,
    f: *mut FileProto,
}

/// 열린 볼륨(루트 폴더). 닫을 때 열려 있던 파일도 닫는다.
pub struct Vol {
    root: *mut FileProto,
    cache: RefCell<Cache>,
}

/// UTF-16 → UTF-8 (짝 안 맞는 대리쌍은 `?`). `out` 에 쓴 바이트 수.
fn utf16_to_utf8(src: &[u16], out: &mut [u8]) -> usize {
    let mut n = 0usize;
    for r in char::decode_utf16(src.iter().copied()) {
        let c = r.unwrap_or('?');
        let mut b = [0u8; 4];
        let s = c.encode_utf8(&mut b).as_bytes();
        if n + s.len() > out.len() {
            break;
        }
        out[n..n + s.len()].copy_from_slice(s);
        n += s.len();
    }
    n
}

/// 경로(`/` 또는 `\` 로 나눔, 앞의 구분자는 있든 없든 루트 기준)를 UEFI 이름(`\` 로 시작, NUL 끝)으로. 길면 `None`.
fn to_uefi_name(path: &str, name: &mut [u16]) -> Option<usize> {
    let mut n = 0usize;
    name[0] = u16::from(b'\\');
    n += 1;
    let mut first = true;
    for c in path.chars() {
        let c = if c == '/' { '\\' } else { c };
        if first {
            first = false;
            if c == '\\' {
                continue;
            }
        }
        if (c as u32) >= 0x1_0000 || n + 2 > name.len() {
            return None;
        }
        name[n] = c as u16;
        n += 1;
    }
    name[n] = 0;
    Some(n)
}

impl Vol {
    /// 손잡이의 SFS 를 열어 루트 폴더를 쥔다.
    pub fn open(t: &BspToken, h: *mut c_void) -> Option<Self> {
        let sfs = super::handle_protocol(t, h, &SFS_GUID) as *mut Sfs;
        if sfs.is_null() {
            return None;
        }
        let mut root: *mut FileProto = core::ptr::null_mut();
        // SAFETY: OpenVolume — 펌웨어 SFS.
        if unsafe { ((*sfs).open_volume)(sfs, &mut root) } != SUCCESS || root.is_null() {
            return None;
        }
        Some(Self { root, cache: RefCell::new(Cache { name: [0; 160], len: 0, f: core::ptr::null_mut() }) })
    }

    fn open_raw(&self, path: &str) -> Option<*mut FileProto> {
        let mut name = [0u16; 200];
        to_uefi_name(path, &mut name)?;
        let mut f: *mut FileProto = core::ptr::null_mut();
        // SAFETY: Open(READ = 1) — 펌웨어 루트 폴더, 이름은 NUL 로 끝남.
        let s = unsafe { ((*self.root).open)(self.root, &mut f, name.as_ptr(), 1, 0) };
        (s == SUCCESS && !f.is_null()).then_some(f)
    }

    /// 볼륨 이름(UTF-8, 없으면 0)
    pub fn label(&self, out: &mut [u8]) -> usize {
        let mut buf = [0u64; 64];
        let mut sz = core::mem::size_of_val(&buf);
        // SAFETY: GetInfo(FILE_SYSTEM_INFO) — buf 는 8 바이트 정렬, sz 바이트.
        let s = unsafe { ((*self.root).get_info)(self.root, &FS_INFO_GUID, &mut sz, buf.as_mut_ptr().cast()) };
        if s != SUCCESS || sz < 40 {
            return 0;
        }
        // FILE_SYSTEM_INFO: Size u64, ReadOnly u8(+7), VolumeSize u64, FreeSpace u64, BlockSize u32, 이름 CHAR16[] (오프셋 36)
        // SAFETY: 위에서 sz ≥ 40 바이트를 받았다. 이름 시작은 2 바이트 정렬(36).
        let w = unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(36).cast::<u16>(), (sz - 36) / 2) };
        let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
        utf16_to_utf8(&w[..end], out)
    }

    fn file_size_of(f: *mut FileProto) -> Option<(u64, bool)> {
        let mut buf = [0u64; 160];
        let mut sz = core::mem::size_of_val(&buf);
        // SAFETY: GetInfo(FILE_INFO) — buf 는 8 바이트 정렬, sz 바이트.
        let s = unsafe { ((*f).get_info)(f, &FILE_INFO_GUID, &mut sz, buf.as_mut_ptr().cast()) };
        // FILE_INFO: Size, FileSize, PhysicalSize, 시각 3×16, Attribute(오프셋 72)
        (s == SUCCESS).then_some((buf[1], buf[9] & 0x10 != 0))
    }

    /// 파일 크기(폴더거나 없으면 `None`)
    pub fn size(&self, path: &str) -> Option<u64> {
        let f = self.open_raw(path)?;
        let r = Self::file_size_of(f);
        // SAFETY: 연 파일 닫기.
        unsafe { ((*f).close)(f) };
        r.filter(|r| !r.1).map(|r| r.0)
    }

    /// `off` 부터 `out` 에 읽는다. 읽은 바이트 수(끝에서 잘림). 없거나 읽기 실패면 `Err(상태)` (0 = 못 엶).
    pub fn read_at(&self, path: &str, off: u64, out: &mut [u8]) -> Result<usize, Status> {
        let mut c = self.cache.borrow_mut();
        let mut name = [0u16; 200];
        let nl = to_uefi_name(path, &mut name).ok_or(0usize)?;
        if c.f.is_null() || c.len != nl || c.name[..nl] != name[..nl] || nl >= c.name.len() {
            if !c.f.is_null() {
                // SAFETY: 캐시해 둔 파일 닫기.
                unsafe { ((*c.f).close)(c.f) };
                c.f = core::ptr::null_mut();
            }
            let f = self.open_raw(path).ok_or(0usize)?;
            if nl < c.name.len() {
                c.name[..nl].copy_from_slice(&name[..nl]);
                c.len = nl;
                c.f = f;
            } else {
                // 이름이 길어 캐시 못 함: 한 번만 읽고 닫음
                let r = Self::read_one(f, off, out);
                // SAFETY: 연 파일 닫기.
                unsafe { ((*f).close)(f) };
                return r;
            }
        }
        let f = c.f;
        let r = Self::read_one(f, off, out);
        if r.is_err() {
            // SAFETY: 실패한 핸들은 버리고 다음에 다시 연다.
            unsafe { ((*f).close)(f) };
            c.f = core::ptr::null_mut();
        }
        r
    }

    fn read_one(f: *mut FileProto, off: u64, out: &mut [u8]) -> Result<usize, Status> {
        // SAFETY: SetPosition·Read — out 은 n 바이트 이상.
        unsafe {
            let s = ((*f).set_position)(f, off);
            if s != SUCCESS {
                return Err(s);
            }
            let mut n = out.len();
            let s = ((*f).read)(f, &mut n, out.as_mut_ptr().cast());
            if s != SUCCESS { Err(s) } else { Ok(n) }
        }
    }

    /// 폴더 `path`(빈 글 = 루트)의 항목을 차례로 `f(이름, 폴더인가, 크기, 고친 때)`(고친 때 = FAT 꼴 `날짜 << 16 | 시각`) 에 준다(`.`·`..` 뺌, 긴 이름 그대로). `f` 가 `false` 를 돌려주면 멈춘다. 폴더를 못 열면 `false`.
    pub fn list(&self, path: &str, mut f: impl FnMut(&str, bool, u64, u32) -> bool) -> bool {
        let Some(d) = self.open_raw(path) else { return false };
        let ok = Self::file_size_of(d).is_some_and(|r| r.1);
        if ok {
            loop {
                let mut buf = [0u64; 160];
                let mut sz = core::mem::size_of_val(&buf);
                // SAFETY: 폴더 Read — 한 번에 FILE_INFO 하나, 끝이면 sz = 0.
                let s = unsafe { ((*d).read)(d, &mut sz, buf.as_mut_ptr().cast()) };
                if s != SUCCESS || sz < 82 {
                    break;
                }
                let is_dir = buf[9] & 0x10 != 0;
                let size = buf[1];
                // SAFETY: 이름은 오프셋 80 부터 NUL 끝 CHAR16, 방금 받은 sz 바이트 안.
                let w = unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>().add(80).cast::<u16>(), (sz - 80) / 2) };
                let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
                let mut nb = [0u8; 768];
                let n = utf16_to_utf8(&w[..end], &mut nb);
                let Ok(name) = core::str::from_utf8(&nb[..n]) else { continue };
                if name == "." || name == ".." || name.is_empty() {
                    continue;
                }
                // EFI_FILE_INFO.ModificationTime (오프셋 56): 연 u16, 월·일·시·분·초 u8
                let t = buf[7].to_le_bytes();
                let (year, month, day, hour, min, sec) = (u32::from(u16::from_le_bytes([t[0], t[1]])), u32::from(t[2]), u32::from(t[3]), u32::from(t[4]), u32::from(t[5]), u32::from(t[6]));
                let mtime = if year < 1980 { 0 } else { ((year - 1980).min(127) << 25) | (month << 21) | (day << 16) | (hour << 11) | (min << 5) | (sec / 2) };
                if !f(name, is_dir, size, mtime) {
                    break;
                }
            }
        }
        // SAFETY: 연 폴더 닫기.
        unsafe { ((*d).close)(d) };
        ok
    }
}

// ---- 쓰기 (새 파일·제자리 덮어쓰기·크기 바꾸기·폴더 만들기·지우기)

/// 경로 앞뒤의 구분자를 뗀다
fn trim_path(p: &str) -> &str {
    p.trim_matches(['\\', '/'])
}

/// `a/b/c` → (`a/b`, `c`)
fn split_leaf(p: &str) -> (&str, &str) {
    match p.rfind(['\\', '/']) {
        Some(i) => (&p[..i], &p[i + 1..]),
        None => ("", p),
    }
}

impl Vol {
    /// 볼륨 정보: (쓰기 보호, 전체 바이트, 빈 바이트)
    fn fs_info(&self) -> Option<(bool, u64, u64)> {
        let mut buf = [0u64; 64];
        let mut sz = core::mem::size_of_val(&buf);
        // SAFETY: GetInfo(FILE_SYSTEM_INFO) — buf 는 8 바이트 정렬, sz 바이트. 구조: Size u64, ReadOnly u8(+7), VolumeSize u64, FreeSpace u64, BlockSize u32.
        let s = unsafe { ((*self.root).get_info)(self.root, &FS_INFO_GUID, &mut sz, buf.as_mut_ptr().cast()) };
        (s == SUCCESS && sz >= 36).then(|| (buf[1] & 0xFF != 0, buf[2], buf[3]))
    }

    /// 이 볼륨이 쓰기 보호인가 (읽을 수 없으면 거짓 — 써 보면 알 수 있다)
    pub fn read_only(&self) -> bool {
        writes_locked() || self.fs_info().is_some_and(|i| i.0)
    }

    /// `path` 를 `len` 바이트로 쓸 빈 자리가 있나 (나눠 쓰기의 첫 조각을 쓰기 전에 — 모자란 채 시작하면 옛 파일만 망가진다). 알 수 없으면 참
    pub fn room_for(&self, path: &str, len: u64) -> bool {
        let Some((_, _, free)) = self.fs_info() else { return true };
        if len <= free {
            return true;
        }
        let old = self.open_mode(trim_path(path), MODE_READ, 0).map_or(0, |f| {
            let n = Self::file_size_of(f).map_or(0, |x| x.0);
            // SAFETY: 연 것 닫기.
            unsafe { ((*f).close)(f) };
            n
        });
        len <= old.saturating_add(free)
    }

    /// 열어 둔 읽기용 파일을 닫는다 (쓰기 앞뒤로 낡은 손잡이를 안 남기게)
    fn drop_cache(&self) {
        let mut c = self.cache.borrow_mut();
        if !c.f.is_null() {
            // SAFETY: 캐시해 둔 파일 닫기.
            unsafe { ((*c.f).close)(c.f) };
            c.f = core::ptr::null_mut();
        }
    }

    fn open_mode(&self, path: &str, mode: u64, attr: u64) -> Result<*mut FileProto, WriteErr> {
        let mut name = [0u16; 200];
        to_uefi_name(path, &mut name).ok_or(WriteErr::Name)?;
        let mut f: *mut FileProto = core::ptr::null_mut();
        // SAFETY: Open — 펌웨어 루트 폴더, 이름은 NUL 로 끝남.
        let s = unsafe { ((*self.root).open)(self.root, &mut f, name.as_ptr(), mode, attr) };
        if s != SUCCESS {
            Err(WriteErr::from_status(s))
        } else if f.is_null() {
            Err(WriteErr::Io(2))
        } else {
            Ok(f)
        }
    }

    /// 폴더 하나(부모는 있어야 함)를 만든다. 이미 폴더면 성공, 파일이면 `WrongKind`
    fn mkdir_one(&self, path: &str) -> Result<(), WriteErr> {
        let f = self.open_mode(path, MODE_READ | MODE_WRITE | MODE_CREATE, ATTR_DIRECTORY)?;
        let is_dir = Self::file_size_of(f).is_some_and(|r| r.1);
        // SAFETY: 연 폴더 닫기.
        unsafe { ((*f).close)(f) };
        if is_dir { Ok(()) } else { Err(WriteErr::WrongKind) }
    }

    /// 폴더 `path` 를 만든다(이미 폴더면 성공). `parents` 가 참이면 없는 부모 폴더도 만든다.
    pub fn mkdir(&self, path: &str, parents: bool) -> Result<(), WriteErr> {
        self.drop_cache();
        if self.read_only() {
            return Err(WriteErr::ReadOnly);
        }
        let p = trim_path(path);
        if p.is_empty() {
            return Ok(());
        }
        if parents {
            for (i, c) in p.char_indices() {
                if (c == '/' || c == '\\') && i > 0 {
                    self.mkdir_one(&p[..i])?;
                }
            }
        }
        self.mkdir_one(p)
    }

    /// `f` 의 `pos` 부터 `data` 를 쓴다 (조각마다 펌웨어 호출). 덜 써지면 `Full`
    fn write_all(f: *mut FileProto, pos: u64, data: &[u8]) -> Result<(), WriteErr> {
        // SAFETY: SetPosition.
        let s = unsafe { ((*f).set_position)(f, pos) };
        if s != SUCCESS {
            return Err(WriteErr::from_status(s));
        }
        for part in data.chunks(WRITE_CHUNK) {
            let mut n = part.len();
            // SAFETY: Write — part 는 n 바이트.
            let s = unsafe { ((*f).write)(f, &mut n, part.as_ptr().cast()) };
            if s != SUCCESS {
                return Err(WriteErr::from_status(s));
            }
            if n != part.len() {
                return Err(WriteErr::Full);
            }
        }
        Ok(())
    }

    /// `f` 의 크기를 `len` 으로 (FILE_INFO 의 FileSize 만 바꿔 SetInfo)
    fn set_size(f: *mut FileProto, len: u64) -> Result<(), WriteErr> {
        let mut buf = [0u64; 160];
        let mut sz = core::mem::size_of_val(&buf);
        // SAFETY: GetInfo(FILE_INFO) — buf 는 8 바이트 정렬, sz 바이트.
        let s = unsafe { ((*f).get_info)(f, &FILE_INFO_GUID, &mut sz, buf.as_mut_ptr().cast()) };
        if s != SUCCESS {
            return Err(WriteErr::from_status(s));
        }
        buf[1] = len; // FileSize
        // SAFETY: SetInfo(FILE_INFO) — 받은 그대로(이름 포함) 돌려주고 FileSize 만 바꿈.
        let s = unsafe { ((*f).set_info)(f, &FILE_INFO_GUID, sz, buf.as_ptr().cast()) };
        if s == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(s)) }
    }

    fn flush_file(f: *mut FileProto) -> Result<(), WriteErr> {
        // SAFETY: Flush.
        let s = unsafe { ((*f).flush)(f) };
        if s == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(s)) }
    }

    /// 쓴 파일이 `data` 와 같은지 본다: 크기, 그리고 [`VERIFY_MAX`] 이하면 내용까지 다시 읽어 비교
    fn verify(f: *mut FileProto, data: &[u8]) -> Result<(), WriteErr> {
        if Self::file_size_of(f).map(|r| r.0) != Some(data.len() as u64) {
            return Err(WriteErr::Verify);
        }
        if data.len() > VERIFY_MAX {
            return Ok(());
        }
        let mut buf = [0u64; 2048]; // 16 KiB
        let mut pos = 0usize;
        // SAFETY: SetPosition.
        if unsafe { ((*f).set_position)(f, 0) } != SUCCESS {
            return Err(WriteErr::Verify);
        }
        while pos < data.len() {
            let mut n = (data.len() - pos).min(core::mem::size_of_val(&buf));
            // SAFETY: Read — buf 는 n 바이트 이상.
            let s = unsafe { ((*f).read)(f, &mut n, buf.as_mut_ptr().cast()) };
            // SAFETY: buf 의 앞 n 바이트를 읽는다 (n ≤ buf 크기).
            let got = unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), n) };
            if s != SUCCESS || n == 0 || got != &data[pos..pos + n] {
                return Err(WriteErr::Verify);
            }
            pos += n;
        }
        Ok(())
    }

    /// 같은 크기의 파일을 덮어쓸 때: 16 KiB 씩 읽어 보고 **달라진 4 KiB 칸만** 쓴다 (쓴 구간은 flush 뒤 다시 읽어 확인).
    /// 펌웨어 쓰기는 주 코어를 세우므로 쓰는 양을 줄인다 (설정 파일 64 KiB 는 대개 앞 4 KiB 만 바뀜)
    fn update_changed(f: *mut FileProto, data: &[u8]) -> Result<(), WriteErr> {
        const BLOCK: usize = 4 << 10;
        let mut buf = [0u64; 2048]; // 16 KiB
        let size = core::mem::size_of_val(&buf);
        for (k, want) in data.chunks(size).enumerate() {
            let at = (k * size) as u64;
            let mut read = |len: usize| -> Option<&[u8]> {
                // SAFETY: SetPosition.
                if unsafe { ((*f).set_position)(f, at) } != SUCCESS {
                    return None;
                }
                let mut n = len;
                // SAFETY: Read — buf 는 len(≤ 16 KiB) 바이트 이상.
                let s = unsafe { ((*f).read)(f, &mut n, buf.as_mut_ptr().cast()) };
                // SAFETY: buf 의 앞 len 바이트를 읽는다.
                (s == SUCCESS && n == len).then(|| unsafe { core::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), len) })
            };
            // 처음 달라진 칸부터 마지막 달라진 칸까지. 읽지 못하면 이 토막 전부
            let span = match read(want.len()) {
                Some(old) => {
                    let mut span: Option<(usize, usize)> = None;
                    for (i, (a, b)) in old.chunks(BLOCK).zip(want.chunks(BLOCK)).enumerate() {
                        if a != b {
                            let from = i * BLOCK;
                            span = Some((span.map_or(from, |s| s.0), from + b.len()));
                        }
                    }
                    span
                }
                None => Some((0, want.len())),
            };
            let Some((from, to)) = span else {
                continue;
            };
            Self::write_all(f, at + from as u64, &want[from..to])?;
            Self::flush_file(f)?;
            if read(want.len()) != Some(want) {
                return Err(WriteErr::Verify);
            }
        }
        Ok(())
    }

    /// 파일 `path` 를 **통째로** 쓴다: 없으면 새로 만들고, 있으면 제자리에서 덮어쓴 뒤 크기를 맞춘다(커지면 늘고 작아지면 줄어듦). `parents` 가 참이면 없는 폴더도 만든다.
    /// 쓰기 전에 빈 용량을 보고(모자라면 아무것도 건드리지 않고 `Full`), 쓴 뒤 flush → 크기·내용을 다시 읽어 확인한다(`Verify`).
    pub fn write_file(&self, path: &str, data: &[u8], parents: bool) -> Result<(), WriteErr> {
        self.drop_cache();
        let info = self.fs_info();
        if writes_locked() || info.is_some_and(|i| i.0) {
            return Err(WriteErr::ReadOnly);
        }
        let p = trim_path(path);
        let (dir, leaf) = split_leaf(p);
        if leaf.is_empty() {
            return Err(WriteErr::Name);
        }
        if parents && !dir.is_empty() {
            self.mkdir(dir, true)?;
        }
        let (f, old_len) = match self.open_mode(p, MODE_READ | MODE_WRITE, 0) {
            Ok(f) => {
                let (len, is_dir) = Self::file_size_of(f).unwrap_or((0, false));
                if is_dir {
                    // SAFETY: 연 것 닫기.
                    unsafe { ((*f).close)(f) };
                    return Err(WriteErr::WrongKind);
                }
                (f, len)
            }
            Err(WriteErr::NotFound) => (core::ptr::null_mut(), 0),
            Err(e) => return Err(e),
        };
        // 빈 용량 점검(클러스터 올림은 모르므로 대략): 자리가 모자라면 옛 내용을 건드리기 전에 거절
        if let Some(i) = info
            && (data.len() as u64) > old_len.saturating_add(i.2)
        {
            if !f.is_null() {
                // SAFETY: 연 것 닫기.
                unsafe { ((*f).close)(f) };
            }
            return Err(WriteErr::Full);
        }
        if !f.is_null() && old_len == data.len() as u64 {
            let r = Self::update_changed(f, data);
            // SAFETY: 연 파일 닫기.
            let c = unsafe { ((*f).close)(f) };
            r?;
            return if c == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(c)) };
        }
        let f = if f.is_null() { self.open_mode(p, MODE_READ | MODE_WRITE | MODE_CREATE, 0)? } else { f };
        let mut r = Self::write_all(f, 0, data);
        if r.is_ok() && old_len > data.len() as u64 {
            r = Self::set_size(f, data.len() as u64);
        }
        if r.is_ok() {
            r = Self::flush_file(f);
        }
        if r.is_ok() {
            r = Self::verify(f, data);
        }
        // SAFETY: 쓴 파일 닫기(닫을 때 펌웨어가 폴더 항목을 확정).
        let c = unsafe { ((*f).close)(f) };
        r?;
        if c == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(c)) }
    }

    /// 있는 파일의 `off` 부터 `data` 를 덮어쓴다 (끝을 넘으면 파일이 늘어남). flush 까지.
    pub fn write_at(&self, path: &str, off: u64, data: &[u8]) -> Result<(), WriteErr> {
        self.drop_cache();
        if self.read_only() {
            return Err(WriteErr::ReadOnly);
        }
        let f = self.open_mode(trim_path(path), MODE_READ | MODE_WRITE, 0)?;
        let is_dir = Self::file_size_of(f).is_some_and(|r| r.1);
        let mut r = if is_dir { Err(WriteErr::WrongKind) } else { Self::write_all(f, off, data) };
        if r.is_ok() {
            r = Self::flush_file(f);
        }
        // SAFETY: 연 것 닫기.
        let c = unsafe { ((*f).close)(f) };
        r?;
        if c == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(c)) }
    }

    /// 있는 파일의 크기를 `len` 으로 줄이거나 늘린다
    pub fn set_len(&self, path: &str, len: u64) -> Result<(), WriteErr> {
        self.drop_cache();
        if self.read_only() {
            return Err(WriteErr::ReadOnly);
        }
        let f = self.open_mode(trim_path(path), MODE_READ | MODE_WRITE, 0)?;
        let is_dir = Self::file_size_of(f).is_some_and(|r| r.1);
        let mut r = if is_dir { Err(WriteErr::WrongKind) } else { Self::set_size(f, len) };
        if r.is_ok() {
            r = Self::flush_file(f);
        }
        // SAFETY: 연 것 닫기.
        let c = unsafe { ((*f).close)(f) };
        r?;
        if c == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(c)) }
    }

    /// 파일(또는 빈 폴더)을 지운다. 없으면 `NotFound`. 폴더는 `allow_dir` 일 때만.
    pub fn delete(&self, path: &str, allow_dir: bool) -> Result<(), WriteErr> {
        self.drop_cache();
        if self.read_only() {
            return Err(WriteErr::ReadOnly);
        }
        let f = self.open_mode(trim_path(path), MODE_READ | MODE_WRITE, 0)?;
        if !allow_dir && Self::file_size_of(f).is_some_and(|r| r.1) {
            // SAFETY: 연 것 닫기.
            unsafe { ((*f).close)(f) };
            return Err(WriteErr::WrongKind);
        }
        // SAFETY: Delete 는 핸들을 닫는다(지우지 못하면 경고 상태를 돌려줌).
        let s = unsafe { ((*f).delete)(f) };
        if s == SUCCESS { Ok(()) } else { Err(WriteErr::from_status(s)) }
    }
}

impl Drop for Vol {
    fn drop(&mut self) {
        let c = self.cache.get_mut();
        if !c.f.is_null() {
            // SAFETY: 캐시해 둔 파일 닫기.
            unsafe { ((*c.f).close)(c.f) };
        }
        // SAFETY: OpenVolume 으로 연 루트 닫기.
        unsafe { ((*self.root).close)(self.root) };
    }
}

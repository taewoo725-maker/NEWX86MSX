// made in Kim.T.W. 수정일 : 2026-11-25
//! 부팅 볼륨 파일 읽기 — `EFI_LOADED_IMAGE`(이 프로그램이 실린 장치) → `EFI_SIMPLE_FILE_SYSTEM` (S1a).
//!
//! 9.0.23 `plat_read`(볼륨 0 = 부팅 장치, `Open(READ)` → `GetInfo(FILE_INFO)` 로 크기 → `Read` 한 번)와 같은 길.
//! **쓰기는 없다**(S1 은 마스터님 USB 의 파일을 바꾸지 않는다 — 기획안 §8-11).

use super::{Guid, SUCCESS, Status};
use crate::BspToken;
use core::ffi::c_void;

const LOADED_IMAGE_GUID: Guid = Guid(0x5b1b_31a1, 0x9562, 0x11d2, [0x8e, 0x3f, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const SFS_GUID: Guid = Guid(0x964e_5b22, 0x6459, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);
const FILE_INFO_GUID: Guid = Guid(0x0957_6e92, 0x6d3f, 0x11d2, [0x8e, 0x39, 0x00, 0xa0, 0xc9, 0x69, 0x72, 0x3b]);

#[repr(C)]
struct LoadedImage {
    revision: u32,
    parent: *mut c_void,
    system_table: *mut c_void,
    device_handle: *mut c_void,
}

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
    delete: *const c_void,
    read: extern "efiapi" fn(this: *mut FileProto, size: *mut usize, buf: *mut c_void) -> Status,
    write: *const c_void,
    get_position: *const c_void,
    set_position: *const c_void,
    get_info: extern "efiapi" fn(this: *mut FileProto, ty: *const Guid, size: *mut usize, buf: *mut c_void) -> Status,
}

/// 읽기 실패 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Error {
    /// 부팅 볼륨을 못 찾음
    NoVolume,
    /// 파일이 없음(또는 열기 실패)
    NotFound,
    /// 받을 자리보다 큼 (파일 크기)
    TooBig(u64),
    /// 읽기 오류
    Io(Status),
}

/// 이 프로그램이 실린 장치(부팅 볼륨이 있는 장치)의 핸들. 장치 경로 비교로 "부팅 USB 가 어느 컨트롤러 밑인가"를 알아낼 때 쓴다.
pub fn boot_device_handle(t: &BspToken) -> Option<*mut c_void> {
    let li = super::handle_protocol(t, super::image(t), &LOADED_IMAGE_GUID) as *const LoadedImage;
    if li.is_null() {
        return None;
    }
    // SAFETY: 펌웨어가 준 LoadedImage.
    let dev = unsafe { (*li).device_handle };
    (!dev.is_null()).then_some(dev)
}

/// 부팅 볼륨 (이 프로그램이 실린 장치의 파일 시스템).
pub struct BootVolume {
    root: *mut FileProto,
}

impl BootVolume {
    pub fn open(t: &BspToken) -> Result<Self, Error> {
        let li = super::handle_protocol(t, super::image(t), &LOADED_IMAGE_GUID) as *const LoadedImage;
        if li.is_null() {
            return Err(Error::NoVolume);
        }
        // SAFETY: 펌웨어가 준 LoadedImage.
        let dev = unsafe { (*li).device_handle };
        let sfs = super::handle_protocol(t, dev, &SFS_GUID) as *mut Sfs;
        if sfs.is_null() {
            return Err(Error::NoVolume);
        }
        let mut root: *mut FileProto = core::ptr::null_mut();
        // SAFETY: OpenVolume — 펌웨어 SFS.
        if unsafe { ((*sfs).open_volume)(sfs, &mut root) } != SUCCESS || root.is_null() {
            return Err(Error::NoVolume);
        }
        Ok(Self { root })
    }

    /// 파일 크기 (없으면 `None`). `path` 는 `\Machines\...` 꼴.
    pub fn size(&self, _t: &BspToken, path: &str) -> Option<u64> {
        let f = self.open_file(path)?;
        let s = file_size(f);
        // SAFETY: 연 파일 닫기.
        unsafe { ((*f).close)(f) };
        s
    }

    /// 파일 전체를 `out` 앞부분에 읽는다. 읽은 바이트 수.
    pub fn read(&self, _t: &BspToken, path: &str, out: &mut [u8]) -> Result<usize, Error> {
        let f = self.open_file(path).ok_or(Error::NotFound)?;
        let r = (|| {
            let sz = file_size(f).ok_or(Error::Io(0))?;
            if sz > out.len() as u64 {
                return Err(Error::TooBig(sz));
            }
            let mut n = sz as usize;
            // SAFETY: Read — out 은 n 바이트 이상.
            let s = unsafe { ((*f).read)(f, &mut n, out.as_mut_ptr().cast()) };
            if s != SUCCESS { Err(Error::Io(s)) } else { Ok(n) }
        })();
        // SAFETY: 연 파일 닫기.
        unsafe { ((*f).close)(f) };
        r
    }

    fn open_file(&self, path: &str) -> Option<*mut FileProto> {
        let mut name = [0u16; 260];
        for (k, c) in path.chars().enumerate() {
            if k + 1 >= name.len() {
                return None;
            }
            name[k] = if c == '/' { u16::from(b'\\') } else if (c as u32) < 0x1_0000 { c as u16 } else { return None };
        }
        let mut f: *mut FileProto = core::ptr::null_mut();
        // SAFETY: Open(READ = 1) — 펌웨어 루트 디렉터리.
        let s = unsafe { ((*self.root).open)(self.root, &mut f, name.as_ptr(), 1, 0) };
        (s == SUCCESS && !f.is_null()).then_some(f)
    }
}

impl Drop for BootVolume {
    fn drop(&mut self) {
        // SAFETY: OpenVolume 으로 연 루트 닫기.
        unsafe { ((*self.root).close)(self.root) };
    }
}

fn file_size(f: *mut FileProto) -> Option<u64> {
    // FILE_INFO: Size(8) FileSize(8) ... + 이름 — 이름이 길 수 있어 넉넉히
    let mut buf = [0u64; 128];
    let mut sz = core::mem::size_of_val(&buf);
    // SAFETY: GetInfo(FILE_INFO) — buf 는 8 바이트 정렬, sz 바이트.
    let s = unsafe { ((*f).get_info)(f, &FILE_INFO_GUID, &mut sz, buf.as_mut_ptr().cast()) };
    (s == SUCCESS).then_some(buf[1])
}

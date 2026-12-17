// made in Kim.T.W. 수정일 : 2026-12-04
//! 켤 때 파일(설정·기종·롬)을 읽는 길. 처음 켤 때는 펌웨어의 부팅 볼륨이고, 기종을 바꿔 다시 켤 때는 이미 넘겨받은 USB 다
//! (넘겨받은 컨트롤러는 펌웨어에 돌려주고 다시 받을 수 없어 그대로 계속 씀).

use core::cell::RefCell;

use hal::BspToken;
use hal::uefi::file::{BootVolume, Error};

use crate::usbmenu::{self, Vol};

pub struct UsbBoot {
    st: io_boot::Storage,
    tsc_hz: u64,
    scratch: &'static mut [u8],
    /// 폴더 목록을 받는 칸 (훑는 동안은 빼 둠 — 훑으며 파일을 읽으므로)
    listing: Option<&'static mut [u8]>,
}

#[allow(clippy::large_enum_variant)] // 켤 때 하나만 만들어 씀
pub enum BootVol {
    Fw(BootVolume),
    Usb(RefCell<UsbBoot>),
}

impl BootVol {
    /// 넘겨받은 USB 로 읽는 길. 작업 칸을 못 잡으면 USB 를 그대로 돌려준다
    #[allow(clippy::result_large_err)] // 실패하면 USB 를 돌려줄 뿐
    pub fn usb(t: &BspToken, st: io_boot::Storage, tsc_hz: u64) -> Result<Self, io_boot::Storage> {
        match (
            hal::uefi::alloc_pages(t, io_boot::CH, false),
            hal::uefi::alloc_pages(t, io_boot::CH, false),
        ) {
            (Some(scratch), Some(listing)) => Ok(Self::Usb(RefCell::new(UsbBoot {
                st,
                tsc_hz,
                scratch,
                listing: Some(listing),
            }))),
            _ => Err(st),
        }
    }

    /// 넘겨받은 USB 를 돌려받음 (펌웨어 길이면 `None`)
    pub fn into_storage(self) -> Option<io_boot::Storage> {
        match self {
            Self::Fw(_) => None,
            Self::Usb(u) => Some(u.into_inner().st),
        }
    }

    pub fn size(&self, t: &BspToken, path: &str) -> Option<u64> {
        match self {
            Self::Fw(v) => v.size(t, path),
            Self::Usb(u) => {
                let u = &mut *u.borrow_mut();
                usbmenu::size_path(&mut u.st, u.tsc_hz, u.scratch, path)
            }
        }
    }

    /// 파일 전체를 `out` 앞부분에 읽는다. 읽은 바이트 수
    pub fn read(&self, t: &BspToken, path: &str, out: &mut [u8]) -> Result<usize, Error> {
        match self {
            Self::Fw(v) => v.read(t, path, out),
            Self::Usb(u) => {
                let u = &mut *u.borrow_mut();
                let sz = usbmenu::size_path(&mut u.st, u.tsc_hz, u.scratch, path)
                    .ok_or(Error::NotFound)?;
                if sz > out.len() as u64 {
                    return Err(Error::TooBig(sz));
                }
                usbmenu::read_path(&mut u.st, u.tsc_hz, u.scratch, path, out).ok_or(Error::Io(0))
            }
        }
    }

    /// 폴더의 파일 이름을 차례로 `f` 에 (false 를 돌려주면 그만). 펌웨어 길은 파일 시스템(`sfs`)을 따로 쓰므로 `false`
    pub fn list(&self, dir: &str, f: &mut dyn FnMut(&str, bool) -> bool) -> bool {
        let Self::Usb(u) = self else { return false };
        let mut p = [0u8; io_svc::PATH_MAX];
        let dir = dir.trim_matches(['\\', '/']);
        if dir.len() > p.len() {
            return false;
        }
        for (o, c) in p.iter_mut().zip(dir.bytes()) {
            *o = if c == b'\\' { b'/' } else { c };
        }
        let (buf, used) = {
            let u = &mut *u.borrow_mut();
            let Some(buf) = u.listing.take() else {
                return false;
            };
            let used = Vol::list(
                &mut u.st,
                u.tsc_hz,
                core::str::from_utf8(&p[..dir.len()]).unwrap_or(""),
                buf,
            );
            (buf, used)
        };
        if let Some(n) = used {
            for e in io_svc::dirent::entries(&buf[..n.min(buf.len())]) {
                if !f(e.name, e.kind == io_svc::dirent::Kind::Dir) {
                    break;
                }
            }
        }
        u.borrow_mut().listing = Some(buf);
        used.is_some()
    }

    /// 넘겨받은 USB 에 작은 파일 하나를 씀
    pub fn write(&self, path: &str, data: &[u8]) -> bool {
        let Self::Usb(u) = self else { return false };
        let u = &mut *u.borrow_mut();
        Vol::save(
            &mut u.st,
            u.tsc_hz,
            path.trim_start_matches(['\\', '/']),
            data,
            u.scratch,
        )
        .fail()
        .is_none()
    }
}

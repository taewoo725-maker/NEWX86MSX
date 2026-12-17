// made in Kim.T.W. 수정일 : 2026-11-28
//! 도구 창(파일 관리자·이미지 만들기·USB 안전 제거 …)이 쓰는 USB 길 — `shell::toolwin::ToolHost` 를 `usbmenu::Vol`(넘겨받은 USB `Storage` 또는 펌웨어 볼륨 `FwVols`) 위에 얹는다 (UI-2).
//!
//! - 목록·크기·읽기는 `Vol` 그대로, 쓰기·폴더 만들기·지우기는 `Vol::save_cur`·`mkdir`·`remove` 를 부른다(지금 고른 볼륨에 쓴다).
//! - 쓰기·폴더 만들기·지우기는 `Vol::save_cur`·`mkdir`·`remove`(USB 쓰기 담당이 두 길에 구현 — 지금 고른 볼륨에 씀)를 부른다. `Fs`(이 길은 못 함)·`ReadOnly` 는 `HostRes::ReadOnly` 로 돌려 창이 화면에 "쓰기 불가"로 알린다.

use crate::usbmenu::{SaveRes, Vol};
use shell::lang::{S, tr};
use shell::menu::Listing;
use shell::toolwin::{HostRes, ToolHost, Txt};

/// 저장 결과 → 도구 창이 알릴 결과
fn res(r: SaveRes) -> HostRes {
    match r {
        SaveRes::Saved => HostRes::Ok,
        SaveRes::NoSpace | SaveRes::TooBig => HostRes::NoSpace,
        SaveRes::NoFolder => HostRes::NoFolder,
        SaveRes::ReadOnly | SaveRes::Fs => HostRes::ReadOnly,
        SaveRes::Busy
        | SaveRes::Fail
        | SaveRes::Usb
        | SaveRes::Timeout
        | SaveRes::Verify
        | SaveRes::Path => HostRes::Fail,
    }
}

/// `Vol` 위의 도구 길
pub struct VolHost<'v> {
    vol: &'v mut dyn Vol,
    tsc_hz: u64,
    scratch: &'v mut [u8],
    /// 넣어 둔 디스크·하드 이미지가 있는가 — 어느 USB 것인지 몰라 부팅 USB 밖의 안전 제거를 막는다
    pub media_in_use: bool,
    /// 뽑아도 된다고 표시한 볼륨들(비트 = 볼륨 번호). 창을 다시 열어도 남도록 메인 고리가 가진 칸을 빌림 —
    /// USB 다시 찾기 뒤 메인 고리가 0 으로 (구조조정 P4 단계 3: 옛 전역 `EJECTED`)
    ejected: &'v mut u32,
}

impl<'v> VolHost<'v> {
    pub fn new(
        vol: &'v mut dyn Vol,
        tsc_hz: u64,
        scratch: &'v mut [u8],
        media_in_use: bool,
        ejected: &'v mut u32,
    ) -> Self {
        Self {
            vol,
            tsc_hz,
            scratch,
            media_in_use,
            ejected,
        }
    }
}

impl ToolHost for VolHost<'_> {
    fn list(&mut self, path: &str, l: &mut Listing) -> bool {
        match self.vol.list(self.tsc_hz, path, self.scratch) {
            Some(used) => {
                l.all = true;
                l.fill(&self.scratch[..used.min(self.scratch.len())]);
                true
            }
            None => false,
        }
    }

    fn list_dirs(&mut self, path: &str, f: &mut dyn FnMut(&str)) -> bool {
        // 날 목록(`scratch`)에서 폴더만 바로 건넨다 — `Listing` 의 255 칸·16 KB 제한 없음
        let Some(used) = self.vol.list(self.tsc_hz, path, self.scratch) else {
            return false;
        };
        for e in io_svc::dirent::entries(&self.scratch[..used.min(self.scratch.len())]) {
            if e.kind == io_svc::dirent::Kind::Dir {
                f(e.name);
            }
        }
        true
    }

    fn size(&mut self, path: &str) -> Option<u64> {
        self.vol.size(self.tsc_hz, path, self.scratch)
    }

    fn read_all(&mut self, path: &str, size: usize, dst: &mut [u8]) -> bool {
        crate::usbmenu::read_file(self.vol, self.tsc_hz, path, size, self.scratch, dst)
    }

    fn write_all(&mut self, path: &str, data: &[u8]) -> HostRes {
        res(self.vol.save_cur(self.tsc_hz, path, data, self.scratch))
    }

    fn mkdir(&mut self, path: &str) -> HostRes {
        res(self.vol.mkdir(self.tsc_hz, path, self.scratch))
    }

    fn remove(&mut self, path: &str) -> HostRes {
        res(self.vol.remove(self.tsc_hz, path, self.scratch))
    }

    fn can_write(&self) -> bool {
        true
    }

    fn can_remove(&self) -> bool {
        true // 되는지는 길이 답한다 (못 하면 `ReadOnly`)
    }

    fn vol_count(&self) -> usize {
        self.vol.vol_count()
    }

    fn vol_name(&self, i: usize) -> &str {
        self.vol.vol_name(i)
    }

    fn vol_cur(&self) -> usize {
        self.vol.vol_cur()
    }

    fn vol_select(&mut self, i: usize) {
        self.vol.vol_select(i);
    }

    fn path_max(&self) -> usize {
        self.vol.path_max()
    }

    fn vol_in_use(&self, i: usize, why: &mut Txt<80>) -> bool {
        if i != 0 && self.media_in_use {
            why.push(tr(S::UeMedia));
            return true;
        }
        false
    }

    fn eject(&mut self, i: usize) -> HostRes {
        // 쓰고 있는 것이 없는 USB: 쓴 것은 이미 확정돼 있다(저장은 끝나고 돌아옴). 더 접근하지 않도록 표시만 한다
        *self.ejected |= 1 << (i & 31);
        HostRes::Ok
    }

    fn vol_ejected(&self, i: usize) -> bool {
        *self.ejected & (1 << (i & 31)) != 0
    }
}

/// 쓸 USB 가 하나도 없을 때의 길: 모든 일이 실패한다 (창이 이유를 화면에 알림)
pub struct NoVol;

impl ToolHost for NoVol {
    fn list(&mut self, _path: &str, _l: &mut Listing) -> bool {
        false
    }
    fn size(&mut self, _path: &str) -> Option<u64> {
        None
    }
    fn read_all(&mut self, _path: &str, _size: usize, _dst: &mut [u8]) -> bool {
        false
    }
    fn write_all(&mut self, _path: &str, _data: &[u8]) -> HostRes {
        HostRes::ReadOnly
    }
    fn mkdir(&mut self, _path: &str) -> HostRes {
        HostRes::ReadOnly
    }
    fn remove(&mut self, _path: &str) -> HostRes {
        HostRes::ReadOnly
    }
    fn can_write(&self) -> bool {
        false
    }
    fn can_remove(&self) -> bool {
        false
    }
    fn vol_count(&self) -> usize {
        0
    }
}

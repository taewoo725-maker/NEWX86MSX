// made in Kim.T.W. 수정일 : 2026-12-22
//! X86 Multimedia 가 MSX 디스크의 파일을 드라이브 글자로 여는 길 (9.0.23 `fe_vhd.inc` 의 `vhd_dfind`·`vhd_dread`, `mmvid_set_disk(&vhd_mmdisk)`).
//! MSX 쪽 재생기가 SETPATH(2Ah)로 "C:\VIDEO\A.MV5" 를 보내고 OPEN(P0P1 = FFFDh)을 하면, 지금 Nextor 가 보는 드라이브 문자 표(`Vhd::lay_lookup`)로
//! 그 글자가 어느 장치인지 알아낸다:
//! - 가상 하드 폴더: 그 폴더 안의 파일을 USB 의 실제 파일로 찾는다 — 찾은 경로는 영상을 읽는 길(USB 직접 읽기)이 그대로 읽는다.
//! - 플로피 이미지(A:·B:)·하드 디스크 이미지(`vhd_img`): 이미지 안의 FAT12/16/32 볼륨을 [`crate::imgfat`] 로 읽어 파일을 찾고, 영상을 읽는 길에는 첫 글자 01h 표식
//!   ([`IMG_TOKEN`])을 주어 보낸다 — 그 경로로 오는 읽기는 이 모듈이 열어 둔 볼륨([`ImgVol`])에서 임의 위치부터 읽는다(9.0.23 `vhd_dread`).
//!
//! **9.0.23 과 다른 곳**: 하드 디스크 이미지의 섹터는 셸이 USB 에서 기다려 읽는 길(`HardDisk` 옛 캐시)이라 코어가 바로 읽을 수 없다. 그래서 하드 이미지 쪽은
//! 섹터 읽는 길([`DiskHost::hd`], `SectorIo`)을 이어 주는 쪽이 있을 때만 열리고, 없으면 9.0.23 의 "읽을 수 없는 이미지"처럼 오류 9 다(지금 셸은 옛 캐시 길을 쓰는 동안
//! USB 호스트를 달지 않으므로 이어 주지 않음 — 플로피 A:·B: 는 메모리 이미지라 그대로 열림). 하드 이미지는 IDE 슬레이브 이미지를 세지 않는다(가상 하드 카트리지로 잇는 길은 마스터 하나뿐).
//! 가상 하드 폴더(`vhd_up`)는 모두 같다.

use crate::fdc::Fdc;
use crate::ide::SectorIo;
use crate::imgfat::{self, ImgFat, SecRd};
use crate::mmusb::{DiskFind, UsbEnt, UsbHost, UsbVol};
use crate::vhd::{Vhd, VHD_N};
use crate::vhdvol::VhdVols;

/// 영상 읽기 길에 주는 이미지 안 파일 표식 (9.0.23 `host[0] = 1; "IMG"`) — 첫 글자 01h, 0 끝
pub const IMG_TOKEN: [u8; 5] = [1, b'I', b'M', b'G', 0];

/// 열어 둔 이미지 볼륨의 섹터 출처
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImgSrc {
    /// 열린 것 없음
    #[default]
    None,
    /// 플로피 이미지(메모리) A: = 0, B: = 1
    Floppy(u8),
    /// 하드 디스크 이미지
    Hard,
}

/// 영상이 열어 둔 이미지 안 볼륨·파일 하나 (9.0.23 `vhd_hf`·`vhd_hf_ok` — 영상은 한 번에 하나). 기계가 쥐고 [`DiskHost`] 가 빌려 쓴다
#[derive(Clone, Debug, Default)]
pub struct ImgVol {
    fat: ImgFat,
    src: ImgSrc,
    /// 열려 있고 파일을 찾은 상태 (`vhd_hf_ok`)
    ok: bool,
}

/// 플로피 이미지 한 장의 섹터 읽기 (9.0.23 `vhd_fdrd`)
struct FdSrc<'a>(&'a [u8]);

impl SecRd for FdSrc<'_> {
    fn rd(&mut self, lba: u32, b: &mut [u8; 512]) -> bool {
        let o = lba as usize * 512;
        match self.0.get(o..o + 512) {
            Some(s) => {
                b.copy_from_slice(s);
                true
            }
            None => false,
        }
    }
}

/// 하드 이미지의 섹터 읽기 (9.0.23 `hd_rd_cb`)
struct HdSrc<'a>(&'a mut dyn SectorIo);

impl SecRd for HdSrc<'_> {
    fn rd(&mut self, lba: u32, b: &mut [u8; 512]) -> bool {
        match self.0.try_read(lba, b) {
            Some(ok) => ok,
            None => self.0.read(lba, b),
        }
    }
}

/// 이미지 볼륨의 시작 섹터: 플로피는 0, 하드는 파티션 표의 `idx` 번째 FAT 볼륨 (없으면 `None`)
fn vol_start(src: ImgSrc, idx: usize, rd: &mut dyn SecRd) -> Option<u32> {
    if let ImgSrc::Floppy(_) = src {
        return Some(0);
    }
    let mut k = 0;
    for n in 0..8 {
        let (st, _) = imgfat::part(rd, n)?;
        if !imgfat::is_fat(rd, st) {
            continue; // FAT 이 아니면 건너뜀
        }
        if k == idx {
            return Some(st);
        }
        k += 1;
    }
    None
}

/// 하드 이미지의 **기다리지 않는** 섹터 읽기 (긴 이름 조회 전용 — MSX 의 포트 쓰기 안에서 불리므로 USB 를 기다리면 안 됨).
/// 아직 없으면 읽기를 걸어만 두고 실패로 답하며 `miss` 를 세움
struct HdNbSrc<'a> {
    io: &'a mut dyn SectorIo,
    miss: bool,
}

impl SecRd for HdNbSrc<'_> {
    fn rd(&mut self, lba: u32, b: &mut [u8; 512]) -> bool {
        let r = self.io.try_read(lba, b);
        self.miss |= r.is_none();
        r == Some(true)
    }
}

/// 진짜 USB 호스트를 감싸 `disk_find` 를 더한다 (영상 명령이 불릴 때 기계가 만들어 씀). 나머지는 모두 안쪽 호스트로 넘김
pub struct DiskHost<'x> {
    pub inner: &'x mut dyn UsbHost,
    /// 가상 하드 볼륨 묶음 (가상 하드 카트리지가 있을 때만 `Some`)
    pub vols: Option<&'x VhdVols<'static>>,
    pub vhd: &'x Vhd,
    /// 열어 둔 이미지 볼륨 (영상 한 번에 하나)
    pub img: &'x mut ImgVol,
    /// 플로피 이미지(A:·B:)가 들어 있는 디스크 컨트롤러
    pub fdc: &'x Fdc<'x>,
    /// 하드 이미지 섹터를 읽는 길 (없으면 하드 이미지 안 파일은 못 엶 — 위 "9.0.23 과 다른 곳")
    pub hd: Option<&'x mut dyn SectorIo>,
}

impl DiskHost<'_> {
    /// 이미지 출처 `src` 의 섹터 읽는 길로 `f` 를 부름. 그 출처가 지금 없으면 `None`
    fn with_src<R>(&mut self, src: ImgSrc, f: impl FnOnce(&mut ImgFat, &mut dyn SecRd) -> R) -> Option<R> {
        match src {
            ImgSrc::None => None,
            ImgSrc::Floppy(d) => {
                let drv = self.fdc.drv.get(usize::from(d))?;
                let data = drv.data.as_deref()?;
                let n = (drv.size as usize).min(data.len());
                if n == 0 {
                    return None;
                }
                Some(f(&mut self.img.fat, &mut FdSrc(&data[..n])))
            }
            ImgSrc::Hard => {
                let h = self.hd.as_deref_mut()?;
                Some(f(&mut self.img.fat, &mut HdSrc(h)))
            }
        }
    }

    /// 이미지 `src` 의 볼륨(하드는 `idx` 번째 FAT 볼륨)에서 `path` 를 열고 표식을 `out` 에 씀 (9.0.23 `vhd_dfind` 의 이미지 쪽)
    fn find_img(&mut self, src: ImgSrc, idx: usize, path: &[u8], out: &mut [u8]) -> DiskFind {
        if out.len() < 8 {
            return DiskFind::NotVhd;
        }
        self.img.ok = false;
        self.img.src = src;
        // 열 볼륨의 시작 섹터: 플로피는 0, 하드는 파티션 표의 idx 번째 FAT 볼륨 (9.0.23 `vhd_img_vol` — 이미지 없음·FAT 아님·그 글자 없음은 -1 = 오류 9)
        let found = self.with_src(src, |fat, rd| {
            let start = vol_start(src, idx, rd)?;
            if !fat.open(rd, start) {
                return None;
            }
            // 앞의 "X:" 를 뗌
            let p = if path.len() >= 2 && path[1] == b':' { &path[2..] } else { path };
            Some(fat.find(rd, p))
        });
        match found.flatten() {
            None => DiskFind::NotVhd, // 볼륨을 못 엶
            Some(None) => DiskFind::Missing,
            Some(Some(size)) => {
                out[..IMG_TOKEN.len()].copy_from_slice(&IMG_TOKEN);
                self.img.ok = true;
                DiskFind::Host(IMG_TOKEN.len() - 1, size)
            }
        }
    }

    /// 9.0.23 `vhd_dfind`. `drive` = 0(A:)부터
    pub fn find(&mut self, drive: usize, path: &[u8], out: &mut [u8]) -> DiskFind {
        let Some(vols) = self.vols else { return DiskFind::NotVhd };
        // i = 가상 하드 슬롯 (예전 배정: C: = 0, `VHD_N` = 하드 이미지), fl = 플로피 번호 (A: = 0)
        let (mut i, mut fl) = (drive as i64 - 2, drive as i64);
        let n = VHD_N as i64;
        // 부팅 때 만든 문자 표(하드 먼저 / Del 이면 플로피 먼저)가 있으면 그것대로, 없으면 옛 배정
        if let Some(l) = self.vhd.lay_lookup(drive) {
            let Some((dv, lun)) = l else { return DiskFind::NotVhd };
            if dv == 1 {
                i = -1;
                fl = i64::from(lun) - 1;
            } else if self.vhd.img.on && dv == 2 {
                i = n;
                fl = -1;
            } else {
                i = i64::from(dv) - 2;
                fl = -1;
            }
        }
        if i < 0 {
            // A:·B: 플로피 이미지 (9.0.23 8.0.114: 막지 않고 다 됨). 디스크가 없는 A:·B:, 읽을 수 없는 이미지는 오류 9
            if !(0..=1).contains(&fl) {
                return DiskFind::NotVhd;
            }
            return self.find_img(ImgSrc::Floppy(fl as u8), 0, path, out);
        }
        if i < n && vols.is_up(i as usize) {
            return match vols.find_in(i as usize, path, out) {
                Some((len, size)) => DiskFind::Host(len, size),
                None => DiskFind::Missing,
            };
        }
        if fl < 0 && i < n {
            return DiskFind::NotVhd; // 표에 있는 하드가 지금은 없음
        }
        // 가상 하드 폴더가 하나라도 있으면 하드 이미지는 없음 (9.0.23 `vhd_any`: 하드 이미지와 가상 하드는 둘 중 하나만)
        if i != n && (0..VHD_N).any(|k| vols.is_up(k)) {
            return DiskFind::NotVhd;
        }
        self.find_img(ImgSrc::Hard, if i == n { 0 } else { i as usize }, path, out)
    }

    /// MSX DOS 드라이브 `drive`(A: = 0)의 `path` (파일·폴더)의 긴 이름을 `out` 에 (소리 쪽 07h → 08h·0Dh).
    /// `None` = 그 글자는 DOS 드라이브가 아님(USB 루트에서 찾으라는 뜻). `Some(0)` = DOS 드라이브지만 긴 이름이 없음(못 찾음·읽을 수 없음 포함).
    /// 가상 하드 폴더는 마운트 때 읽어 둔 표(메모리), 플로피는 메모리 이미지라 USB 를 기다리지 않는다. 하드 이미지는 섹터 길([`DiskHost::hd`])의 기다리지 않는 읽기만 씀:
    /// 필요한 섹터가 아직 없으면 이번에는 `Some(0)` (읽기는 걸려 있어 다음에 물으면 나올 수 있음).
    /// 영상이 열어 둔 이미지 볼륨([`ImgVol`])은 건드리지 않는다
    pub fn lfn(&mut self, drive: usize, path: &[u8], out: &mut [u8]) -> Option<usize> {
        let vols = self.vols;
        let up = |k: usize| k < VHD_N && vols.is_some_and(|v| v.is_up(k));
        let any_up = (0..VHD_N).any(up);
        // i = 가상 하드 슬롯 (`VHD_N` = 하드 이미지, -1 = 플로피), fl = 플로피 번호 — [`DiskHost::find`] 와 같은 배정
        let n = VHD_N as i64;
        let (i, fl) = match self.vhd.lay_lookup(drive) {
            Some(None) => return None, // 표에 없는 글자
            Some(Some((1, lun))) => (-1, i64::from(lun) - 1),
            Some(Some((2, _))) if self.vhd.img.on => (n, -1),
            Some(Some((dv, _))) => (i64::from(dv) - 2, -1),
            None if drive < 2 => {
                self.fdc.drv.get(drive)?.data.as_deref()?; // 표가 없으면 디스크가 든 A:·B: 만
                (-1, drive as i64)
            }
            None => {
                let k = drive - 2;
                if !up(k) && (any_up || !self.vhd.img.on || k >= VHD_N) {
                    return None;
                }
                (k as i64, -1)
            }
        };
        let (src, idx) = if i < 0 {
            match u8::try_from(fl) {
                Ok(d @ 0..=1) => (ImgSrc::Floppy(d), 0),
                _ => return Some(0),
            }
        } else if i < n && up(i as usize) {
            return Some(vols.and_then(|v| v.long_name_in(i as usize, path, out)).unwrap_or(0));
        } else if i != n && any_up {
            return Some(0); // 표에 있는 하드가 지금은 없음
        } else {
            (ImgSrc::Hard, if i == n { 0 } else { i as usize })
        };
        let path = if path.len() >= 2 && path[1] == b':' { &path[2..] } else { path };
        let mut look = |rd: &mut dyn SecRd| vol_start(src, idx, rd).and_then(|st| imgfat::long_name(rd, st, path, out));
        let found = match src {
            ImgSrc::Floppy(d) => self.fdc.drv.get(usize::from(d)).and_then(|drv| {
                let data = drv.data.as_deref()?;
                look(&mut FdSrc(&data[..(drv.size as usize).min(data.len())]))
            }),
            _ => self.hd.as_deref_mut().and_then(|h| {
                let mut nb = HdNbSrc { io: h, miss: false };
                let r = look(&mut nb);
                // 하나라도 못 읽었으면 버림: 파티션을 못 읽고 건너뛰면 다른 볼륨의 이름이 나올 수 있음
                r.filter(|_| !nb.miss)
            }),
        };
        Some(found.unwrap_or(0))
    }

    /// 9.0.23 `vhd_dread`: 열어 둔 이미지 안 파일의 `off` 부터 읽기
    fn read_img(&mut self, off: u32, buf: &mut [u8]) -> bool {
        if !self.img.ok {
            return false;
        }
        let src = self.img.src;
        self.with_src(src, |fat, rd| fat.read(rd, off, buf)).unwrap_or(false)
    }
}

impl UsbHost for DiskHost<'_> {
    fn vols(&mut self, out: &mut [UsbVol]) -> i32 {
        self.inner.vols(out)
    }
    fn list(&mut self, dir: &[u8], out: &mut [UsbEnt]) -> i32 {
        self.inner.list(dir, out)
    }
    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
        // 첫 글자 01h = 이미지 안 파일 (9.0.23 영상이 표식이면 `MmDisk.read` 로 읽음)
        if path.first() == Some(&1) {
            return self.read_img(off, buf);
        }
        self.inner.read_at(path, off, buf)
    }
    fn list_range(&mut self, dir: &[u8], skip: u32, out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        self.inner.list_range(dir, skip, out)
    }
    // 기다리지 않는 읽기는 호스트가 받으면 그대로 넘긴다 (이미지 안 파일 `01h` 는 늘 기다리는 읽기)
    fn read_stream_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        if path.first() == Some(&1) {
            return Some(self.read_img(off, buf));
        }
        self.inner.read_stream_nb(path, off, buf)
    }
    fn read_vid_nb(&mut self, which: u8, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        if path.first() == Some(&1) {
            return Some(self.read_img(off, buf));
        }
        self.inner.read_vid_nb(which, path, off, buf)
    }
    fn nb_chunk(&self) -> u32 {
        self.inner.nb_chunk()
    }
    fn sep(&self) -> u8 {
        self.inner.sep()
    }
    fn now_ms(&mut self) -> Option<u32> {
        self.inner.now_ms()
    }
    fn can_write(&self) -> bool {
        self.inner.can_write()
    }
    fn write_file(&mut self, path: &[u8], data: &[u8]) -> bool {
        self.inner.write_file(path, data)
    }
    fn make_dir(&mut self, path: &[u8]) -> bool {
        self.inner.make_dir(path)
    }
    fn delete_file(&mut self, path: &[u8]) -> bool {
        self.inner.delete_file(path)
    }
    fn write_error(&self) -> u8 {
        self.inner.write_error()
    }
    fn has_disk(&self) -> bool {
        self.vols.is_some()
    }
    fn disk_lfn(&mut self, drive: usize, path: &[u8], out: &mut [u8]) -> Option<usize> {
        self.lfn(drive, path, out)
    }
    fn disk_find(&mut self, drive: usize, path: &[u8], out: &mut [u8]) -> DiskFind {
        self.find(drive, path, out)
    }
}

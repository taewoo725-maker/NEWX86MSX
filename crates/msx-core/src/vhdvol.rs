// made in Kim.T.W. 수정일 : 2026-12-22
//! 가상 하드 볼륨 묶음 — USB 폴더 여섯 개(C~H)를 [`crate::vfat::Vf`] 로 마운트해 두고 [`crate::vhd::VhdHost`] 로 내준다 (9.0.23 `fe_vhd.inc` 의
//! `vhd_vol[]`·`vhd_mount_all`·`vhd_sync_all`·`vhd_unmount_all`·`vhd_sector`).
//!
//! 큰 배열(FAT·파일 표·덮개 등)은 부르는 쪽이 준다(할당 없음). USB 는 호출마다 [`UsbHost`] 로 받는다(기계가 쥔 것을 빌려 씀).
//! 9.0.23 와 다른 점: (1) USB 쪽 쓰기(파일 쓰기·폴더 만들기·지우기)는 [`UsbHost::write_file`] 등이 `true` 를 돌려줄 때만 한다 — 그렇지 않은 USB 에서는
//! MSX 가 쓴 것이 메모리 덮개에만 남고(끝나면 사라짐) 되쓰기([`VhdVols::sync_all`])는 하지 않는다. (2) 시계가 없는 USB 라 파일 날짜는 기본값.
//! (3) MSX-DOS2(IDE) 판(`vhd_dos_mode`)은 [`VhdIdeIo`] 로 IDE 장치를 받친다 (`Msx::vhd_ide_attach`).

use crate::mmusb::{UsbEnt, UsbHost};
use crate::vfat::{Vf, VfErr, VfHost, VfHostEnt, VfIo, VfPool, VfWork, VF_DOS1, VF_FAT12};
use crate::vhd::{HdRes, VhdHost, E_DISK, E_WRERR, VHD_N};

/// 가상 하드 볼륨 여섯 개와 그 작업 자리
pub struct VhdVols<'a> {
    pub vf: [Vf<'a>; VHD_N],
    pub pool: VfPool<'a>,
    pub work: VfWork<'a>,
    /// USB 목록을 받아 [`VfHostEnt`] 로 바꾸는 자리 ([`crate::vfat::VF_ENTS`] 개 이상)
    pub ue: &'a mut [UsbEnt],
    /// 되쓰기에서 파일 하나를 모으는 자리
    pub tmp: &'a mut [u8],
    changed: [bool; VHD_N],
    /// VFAT 긴 이름 조각을 만듦 (ini `VfatLfn`, 기본 켬)
    pub lfn: bool,
    /// 마지막 되쓰기 오류 이유 ("" = 없음)
    pub last_err: &'static str,
}

/// [`UsbHost`] 위의 [`VfHost`]
struct UsbVf<'x> {
    usb: &'x mut dyn UsbHost,
    ue: &'x mut [UsbEnt],
    /// MSX 의 섹터 읽기면 참 — 기다리지 않는 읽기(아직이면 `Pending`). 마운트·되쓰기는 거짓 — 끝까지 읽는다(되쓰기가 중간에 끊기면 안 됨)
    nb: bool,
}

impl UsbVf<'_> {
    /// `\` 구분 경로 → USB 구분 글자 경로
    fn conv(&self, p: &[u8], out: &mut [u8; 512]) -> usize {
        let sep = self.usb.sep();
        let n = p.len().min(512);
        for i in 0..n {
            out[i] = if p[i] == b'\\' { sep } else { p[i] };
        }
        n
    }
}

impl VfHost for UsbVf<'_> {
    fn list(&mut self, path: &[u8], out: &mut [VfHostEnt]) -> i32 {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        let cap = self.ue.len().min(out.len());
        let n = self.usb.list(&p[..pn], &mut self.ue[..cap]);
        if n < 0 {
            return -1;
        }
        let mut k = 0usize;
        for e in self.ue.iter().take(n as usize) {
            let nl = e.name.iter().position(|&b| b == 0).unwrap_or(e.name.len());
            let nm = &e.name[..nl];
            // 9.0.23 vh_list: ".", "..", 드라이브 이름("1:"), 설정 파일 X86MSX.VHD 는 MSX 에 안 보임
            if nm == b"." || nm == b".." || (nm.len() >= 2 && nm[1] == b':') || nm.eq_ignore_ascii_case(crate::vhd::VHD_CFG.as_bytes()) || nl > 255 {
                continue;
            }
            if k >= out.len() {
                break;
            }
            out[k] = VfHostEnt::EMPTY;
            out[k].set_name(nm);
            out[k].is_dir = e.is_dir;
            out[k].size = e.size;
            k += 1;
        }
        k as i32
    }

    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> VfIo {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        let r = if self.nb { self.usb.read_at_nb(&p[..pn], off, buf) } else { Some(self.usb.read_at(&p[..pn], off, buf)) };
        match r {
            Some(true) => VfIo::Ok,
            Some(false) => VfIo::Fail,
            None => VfIo::Pending,
        }
    }

    fn write(&mut self, path: &[u8], data: &[u8]) -> bool {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        self.usb.write_file(&p[..pn], data)
    }

    fn write_nb(&mut self, path: &[u8], data: &[u8]) -> Option<bool> {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        if self.nb { self.usb.write_file_nb(&p[..pn], data) } else { Some(self.usb.write_file(&p[..pn], data)) }
    }

    fn mkdir(&mut self, path: &[u8]) -> bool {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        if self.nb { self.usb.make_dir_nb(&p[..pn]) } else { self.usb.make_dir(&p[..pn]) }
    }

    fn del(&mut self, path: &[u8]) -> bool {
        let mut p = [0u8; 512];
        let pn = self.conv(path, &mut p);
        if self.nb { self.usb.delete_file_nb(&p[..pn]) } else { self.usb.delete_file(&p[..pn]) }
    }

    fn now_ms(&mut self) -> Option<u32> {
        self.usb.now_ms()
    }
}

impl<'a> VhdVols<'a> {
    pub fn new(vf: [Vf<'a>; VHD_N], pool: VfPool<'a>, work: VfWork<'a>, ue: &'a mut [UsbEnt], tmp: &'a mut [u8]) -> Self {
        Self { vf, pool, work, ue, tmp, changed: [false; VHD_N], lfn: true, last_err: "" }
    }

    /// 하드 `i`(0~5) 에 폴더 `root`(`0:\Storage Device\VMFolder\NEXTORA` 꼴)를 `mb` MB·`kind`(VF_*) 로 마운트. 성공하면 "내용이 바뀜"을 한 번 알림.
    /// 실패하면 이유 글 ("size"·"folder"·"root"·"full"·"memory") — "full" 이면 [`VhdVols::need_mb`] 가 필요한 용량
    pub fn mount(&mut self, i: usize, usb: &mut dyn UsbHost, root: &[u8], mb: u32, kind: i32) -> Result<(), &'static str> {
        let mut h = UsbVf { usb, ue: &mut *self.ue, nb: false };
        let r = self.vf[i].mount(&mut self.pool, &mut h, &mut self.work, root, mb, kind, i as u32 + 1, self.lfn);
        if r.is_ok() {
            self.changed[i] = true;
        }
        r
    }

    /// 마운트 실패("full")에서 폴더가 필요로 하는 MB
    pub fn need_mb(&self, i: usize) -> u32 {
        self.vf[i].need_mb()
    }

    /// 마운트를 시도한 볼륨의 형식 (VF_DOS1·VF_FAT12·VF_FAT16 — 'full' 로 못 올린 칸에서도 시도한 형식, 9.0.23 `vhd_vol[i].kind`)
    pub fn vol_kind(&self, i: usize) -> i32 {
        self.vf[i].kind
    }

    /// 앱 기록(진단): MSX 가 열어 읽기 시작한 파일·되쓴 파일을 가져가고 비움 — `cb(하드 번호 0~5, 폴더 아래 경로, 크기, 되씀)`
    pub fn take_log(&mut self, mut cb: impl FnMut(usize, &[u8], u32, bool)) {
        for (i, v) in self.vf.iter_mut().enumerate() {
            v.take_log(|p, sz, w| cb(i, p, sz, w));
        }
    }

    /// 바뀐 것이 있는 볼륨이 있는가
    pub fn any_dirty(&self) -> bool {
        self.vf.iter().any(|v| v.is_mounted() && v.dirty)
    }

    /// 지금까지 MSX 가 쓴 섹터 수의 합(되풀이 감김) — 값이 안 바뀌면 MSX 가 쓰기를 쉬는 중
    pub fn write_seq(&self) -> u32 {
        self.vf.iter().fold(0u32, |a, v| a.wrapping_add(v.wr_seq))
    }

    /// 바뀐 것을 USB 에 반영 (9.0.23 `vhd_sync_all`). USB 가 쓰기를 못 하면(`can_write` 거짓) 아무것도 안 함. `budget_ms` 0 = 끝까지. 오류가 난 볼륨 수
    pub fn sync_all(&mut self, usb: &mut dyn UsbHost, budget_ms: u32) -> u32 {
        self.sync_all_as(usb, budget_ms, false)
    }

    /// [`VhdVols::sync_all`] 의 기다리지 않는 판: 파일 쓰기는 IO 코어에 맡기고 답이 아직이면 그 자리에서 멈춘다(바뀐 채로 남아 다음에 이어 함).
    /// 메인 고리의 되쓰기가 쓴다 — 본 코어가 USB 쓰기를 기다리지 않는다. 끝낼 때·메뉴는 [`VhdVols::sync_all`]
    pub fn sync_all_nb(&mut self, usb: &mut dyn UsbHost, budget_ms: u32) -> u32 {
        self.sync_all_as(usb, budget_ms, true)
    }

    fn sync_all_as(&mut self, usb: &mut dyn UsbHost, budget_ms: u32, nb: bool) -> u32 {
        if !usb.can_write() {
            return 0;
        }
        let mut bad = 0;
        let mut h = UsbVf { usb, ue: &mut *self.ue, nb };
        for i in 0..VHD_N {
            if !self.vf[i].is_mounted() || !self.vf[i].dirty {
                continue;
            }
            let r = self.vf[i].sync2(&mut self.pool, &mut h, &mut self.work, &mut *self.tmp, budget_ms);
            if !r.err.is_empty() {
                self.last_err = r.err;
                bad += 1;
                // 9.0.23 은 오류가 나도 "깨끗함"으로 돌려 USB 에 못 간 내용을 다음 쓰기 때까지 잊었다. 여기서는 바뀐 채로 두어 위쪽이 알림을 띄우고 나중에 다시 시도하게 한다(쓰기 실패는 오류).
                self.vf[i].dirty = true;
            }
        }
        bad
    }

    /// 모든 볼륨을 내린다 (먼저 [`VhdVols::sync_all`])
    pub fn unmount_all(&mut self) {
        for i in 0..VHD_N {
            self.vf[i].unmount(&mut self.pool);
        }
    }

    /// 짧은 이름 경로의 파일 → 호스트 전체 경로·크기
    pub fn find_file(&self, path: &[u8], out: &mut [u8]) -> Option<(usize, u32)> {
        self.vf.iter().find_map(|v| v.find_file(path, out))
    }

    /// 가상 하드 `i` 가 마운트돼 있는가
    pub fn is_up(&self, i: usize) -> bool {
        self.vf.get(i).is_some_and(|v| v.is_mounted())
    }

    /// 가상 하드 `i` 안의 짧은 이름 경로의 파일 → 호스트 전체 경로·크기 (9.0.23 `vf_find_file(&vhd_vol[i], …)`, `vhd_dfind` 가 씀)
    pub fn find_in(&self, i: usize, path: &[u8], out: &mut [u8]) -> Option<(usize, u32)> {
        self.vf.get(i)?.find_file(path, out)
    }

    /// 가상 하드 `i` 안의 짧은 이름 경로(파일·폴더)의 긴 이름 (소리 쪽 긴 이름 조회)
    pub fn long_name_in(&self, i: usize, path: &[u8], out: &mut [u8]) -> Option<usize> {
        self.vf.get(i)?.long_name(path, out)
    }

    /// MSX-DOS2 방식(매퍼 RAM 필요)으로 올라올 볼륨이 마운트돼 있는가 (9.0.23 `dos2_needed` 의 폴더 쪽: DOS1 형식이 아니고 DOS1 모양 FAT12 도 아님)
    pub fn dos2_needed(&self) -> bool {
        self.vf.iter().any(|v| v.is_mounted() && v.kind != VF_DOS1 && !(v.kind == VF_FAT12 && v.dos1geo))
    }

    fn rd(&mut self, i: usize, usb: &mut dyn UsbHost, lba: u32, buf: &mut [u8; 512]) -> HdRes {
        let mut h = UsbVf { usb, ue: &mut *self.ue, nb: true };
        match self.vf[i].read(&self.pool, &mut h, lba, buf) {
            Ok(()) => HdRes::Ok,
            Err(VfErr::Pending) => HdRes::Pending,
            Err(VfErr::Fail) => HdRes::Err(E_DISK),
        }
    }

    fn wr(&mut self, i: usize, lba: u32, buf: &[u8; 512]) -> HdRes {
        match self.vf[i].write(&mut self.pool, lba, buf) {
            Ok(()) => HdRes::Ok,
            Err(_) => HdRes::Err(E_WRERR),
        }
    }
}

/// [`VhdVols`] + USB 를 [`VhdHost`] 로 (하이퍼콜이 불릴 때 기계가 만들어 씀)
pub struct VolsHost<'x, 'a> {
    pub vols: Option<&'x mut VhdVols<'a>>,
    pub usb: Option<&'x mut dyn UsbHost>,
}

impl VhdHost for VolsHost<'_, '_> {
    fn hd_up(&self, i: usize) -> bool {
        self.vols.as_deref().is_some_and(|v| v.vf[i].is_mounted())
    }

    fn hd_total(&self, i: usize) -> u32 {
        self.vols.as_deref().map_or(0, |v| v.vf[i].total)
    }

    fn hd_dos1_ok(&self, i: usize, few_segs: bool) -> bool {
        self.vols.as_deref().is_some_and(|v| {
            let f = &v.vf[i];
            f.kind == VF_DOS1 || (f.kind == VF_FAT12 && f.dos1geo && few_segs)
        })
    }

    fn hd_read(&mut self, i: usize, lba: u32, buf: &mut [u8; 512]) -> HdRes {
        match (self.vols.as_deref_mut(), self.usb.as_deref_mut()) {
            (Some(v), Some(u)) => v.rd(i, u, lba, buf),
            _ => HdRes::Err(E_DISK),
        }
    }

    fn hd_write(&mut self, i: usize, lba: u32, buf: &[u8; 512]) -> HdRes {
        match self.vols.as_deref_mut() {
            Some(v) => v.wr(i, lba, buf),
            None => HdRes::Err(E_WRERR),
        }
    }

    fn hd_take_changed(&mut self, i: usize) -> bool {
        self.vols.as_deref_mut().is_some_and(|v| core::mem::take(&mut v.changed[i]))
    }
}

/// IDE (Sunrise) 판 (9.0.23 `vhd_dos_mode`): IDE 마스터·슬레이브 두 장치가 함께 빌려 쓰는 볼륨 묶음 + USB
pub(crate) struct VhdIde<'x, 'a> {
    pub vols: &'x mut VhdVols<'a>,
    pub usb: &'x mut dyn UsbHost,
}

/// 가상 하드 `i` 를 IDE 장치의 섹터 저장소로 (9.0.23 `vhd_ide_rd`·`vhd_ide_wr`: 볼륨은 이미 하드 디스크 모양 — 섹터 0 = MBR, LBA 그대로)
pub(crate) struct VhdIdeIo<'r, 'x, 'a> {
    pub sh: &'r core::cell::RefCell<VhdIde<'x, 'a>>,
    pub i: usize,
}

impl VhdIdeIo<'_, '_, '_> {
    fn rd(&mut self, lba: u32, buf: &mut [u8; 512]) -> HdRes {
        let mut g = self.sh.borrow_mut();
        let VhdIde { vols, usb } = &mut *g;
        if !vols.is_up(self.i) || lba >= vols.vf[self.i].total {
            return HdRes::Err(E_DISK);
        }
        vols.rd(self.i, &mut **usb, lba, buf)
    }

    fn wr(&mut self, lba: u32, buf: &[u8; 512]) -> HdRes {
        let mut g = self.sh.borrow_mut();
        let vols = &mut *g.vols;
        if !vols.is_up(self.i) || lba >= vols.vf[self.i].total {
            return HdRes::Err(E_WRERR);
        }
        vols.wr(self.i, lba, buf)
    }
}

impl crate::ide::SectorIo for VhdIdeIo<'_, '_, '_> {
    fn read(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        self.rd(lba, buf) == HdRes::Ok
    }
    fn read_nb(&mut self, lba: u32, buf: &mut [u8; 512]) -> Option<bool> {
        self.try_read(lba, buf)
    }
    fn write(&mut self, lba: u32, buf: &[u8; 512]) -> bool {
        self.wr(lba, buf) == HdRes::Ok
    }
    fn try_read(&mut self, lba: u32, buf: &mut [u8; 512]) -> Option<bool> {
        match self.rd(lba, buf) {
            HdRes::Ok => Some(true),
            HdRes::Pending => None,
            HdRes::Err(_) => Some(false),
        }
    }
    fn try_write(&mut self, lba: u32, buf: &[u8; 512]) -> Option<bool> {
        Some(self.wr(lba, buf) == HdRes::Ok)
    }
}

impl core::fmt::Debug for VhdVols<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("VhdVols")
    }
}


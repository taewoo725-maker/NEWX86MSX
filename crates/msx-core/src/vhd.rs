// made in Kim.T.W. 수정일 : 2026-12-16
//! X86MSX 가상 디스크(VHD) 카트리지 — Nextor 커널 + X86MSX 드라이버 뱅크, 하이퍼콜 포트 3Ah~3Fh (9.0.23 `kernel\fe_vhd.inc` 의 카트리지·하이퍼콜 부분).
//!
//! 카트리지 "X86MSX VHD (NEXTOR2.X / NEXTOR3.X)" = Nextor 커널(USB `Machines\Shared Roms` 의 `Nextor-2.1.4.base.dat` 등)
//! 에 이 쪽이 붙이는 드라이버 뱅크 ([`build_rom`]). 매퍼 [`crate::cart::Mapper::Vhd`] (`LD (6000h),A` 로 16 KiB 뱅크).
//! 드라이버는 `OUT (3Ah~3Fh)` 만 하고, 이 모듈이 Z80 레지스터·메모리를 직접 읽고 써서 결과를 돌려준다 ([`Vhd::call`]).
//! 안쪽 장치 1 = 플로피 (LUN 1 = A, LUN 2 = B: 드라이브 A·B 에 넣은 디스크 이미지), 장치 2~7 = 가상 하드 1~6 ([`crate::vfat`]).
//! 드라이브 문자 (8.7.40): 실기처럼 하드 먼저 (A: 하드, 그 뒤 플로피), 부팅 중 Del 이면 플로피 먼저 — [`Vhd::lay_build`].
//!
//! 9.0.23 와 다른 점: (1) 하이퍼콜은 `OUT` 명령이 끝난 뒤 다음 명령 앞에서 처리한다(결과는 같음 — 그 사이에 CPU 가 하는 일이 없다).
//! (2) 호스트 읽기가 아직이면([`HdRes::Pending`]) 같은 호출을 나중에 다시 한다(레지스터는 끝에서만 바꿔 다시 해도 같음).
//! (3) 플로피 "바뀜" 서명은 경로가 아니라 크기+첫 섹터 (이 쪽 드라이브는 경로를 모름).
//! 하드 디스크 이미지를 장치 2(C:)로 내는 `vhd_img` 길은 [`ImgPort`] — 섹터 읽고 쓰기는 셸이 USB 에서 해 주므로 우편함으로 주고받고 그동안 [`HdRes::Pending`].

use crate::fdc::Fdc;
use crate::mem::MemoryMap;
use crate::z80::Z80;

/// 이어 읽기 열쇠 (HL·LBA·섹터 수·쓰기·장치) — 같은 DEV_RW 호출이 다시 왔는지 본다
type RwKey = (u16, u32, u8, bool, u8);

#[path = "vhd_tab.rs"]
mod tab;
pub use tab::{VHD_DRV, VHD_DRV3};

/// 가상 하드 개수 (C~H)
pub const VHD_N: usize = 6;

/// 하이퍼콜 오류 코드 (Nextor 드라이버 규격)
pub const E_OK: u8 = 0;
pub const E_WRERR: u8 = 0xFE;
pub const E_DISK: u8 = 0xFD;
pub const E_NRDY: u8 = 0xFC;
pub const E_RNF: u8 = 0xF9;
pub const E_WPROT: u8 = 0xF8;
pub const E_IDEVL: u8 = 0xB5;

/// 호스트 섹터 일 결과
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HdRes {
    Ok,
    /// 오류 코드 (`E_*`)
    Err(u8),
    /// 아직 — 나중에 다시
    Pending,
}

/// 가상 하드 볼륨들을 내주는 쪽 (프런트엔드가 [`crate::vfat::Vf`] 들로 구현)
pub trait VhdHost {
    /// 하드 `i`(0~5) 가 마운트돼 있는가
    fn hd_up(&self, i: usize) -> bool;
    /// 섹터 수
    fn hd_total(&self, i: usize) -> u32;
    /// DOS1 로 쓸 수 있는 하드인가 (`kind == DOS1 || (FAT12 && dos1geo && few_segs)`)
    fn hd_dos1_ok(&self, i: usize, few_segs: bool) -> bool;
    fn hd_read(&mut self, i: usize, lba: u32, buf: &mut [u8; 512]) -> HdRes;
    fn hd_write(&mut self, i: usize, lba: u32, buf: &[u8; 512]) -> HdRes;
    /// "내용이 바뀜" 표시를 읽고 지움 (마운트·폴더 변경 뒤 한 번 2 로 알림)
    fn hd_take_changed(&mut self, i: usize) -> bool;
}

impl core::fmt::Debug for dyn VhdHost + '_ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("dyn VhdHost")
    }
}

/// 호스트가 없을 때 쓰는 자리: 연결된 하드 없음
pub struct NoVhdHost;

impl VhdHost for NoVhdHost {
    fn hd_up(&self, _i: usize) -> bool {
        false
    }
    fn hd_total(&self, _i: usize) -> u32 {
        0
    }
    fn hd_dos1_ok(&self, _i: usize, _few_segs: bool) -> bool {
        false
    }
    fn hd_read(&mut self, _i: usize, _lba: u32, _buf: &mut [u8; 512]) -> HdRes {
        HdRes::Err(E_NRDY)
    }
    fn hd_write(&mut self, _i: usize, _lba: u32, _buf: &[u8; 512]) -> HdRes {
        HdRes::Err(E_NRDY)
    }
    fn hd_take_changed(&mut self, _i: usize) -> bool {
        false
    }
}

/// 하드 디스크 이미지를 장치 2(C:)로 내는 길 (9.0.23 `vhd_img`, `fe_vhd.inc` 의 `vhd_dev_ok`·`vhd_secs`·`vhd_sector`·`vhd_lay_build`·DEV_INFO).
/// 섹터 일은 셸이 USB 에서 하므로(기다리지 않음) 우편함으로 주고받는다: 하이퍼콜이 요청을 걸고 [`HdRes::Pending`] → 셸이 [`ImgPort::request`] 로 보고
/// 처리해 [`ImgPort::complete_read`]·[`ImgPort::complete_write`]·[`ImgPort::fail`] 로 답함 → 같은 하이퍼콜을 다시 하면 그 답을 받아 간다.
/// 이미지는 MBR 째로 장치 2 의 LUN 1 (파티션 구간 `vhd_img_off`·`vhd_img_n` 은 9.0.23 도 하드 넣기에서는 늘 0 — 구간 없이 통째).
#[derive(Clone, Debug)]
pub struct ImgPort {
    /// 이미지가 장치 2 로 이어져 있는가 (`vhd_img`)
    pub on: bool,
    /// 이미지 섹터 수 (`hd_secs`)
    pub secs: u32,
    /// 이어진 뒤 DEV_STATUS 가 "바뀜"(2)을 한 번 알림 (`vhd_img_chg`)
    chg: bool,
    /// 걸어 둔 요청 (쓰기인가, 섹터)
    wait: Option<(bool, u32)>,
    /// 끝난 요청 (쓰기인가, 섹터, 성공인가) — 같은 요청을 다시 하면 가져감
    done: Option<(bool, u32, bool)>,
    /// 쓸 자료(요청) · 읽은 자료(답)
    data: [u8; 512],
}

impl Default for ImgPort {
    fn default() -> Self {
        Self { on: false, secs: 0, chg: false, wait: None, done: None, data: [0; 512] }
    }
}

impl ImgPort {
    /// 이미지를 장치 2 로 이음 (`vhd_img = 1; vhd_img_chg()`)
    pub fn attach(&mut self, secs: u32) {
        self.on = true;
        self.secs = secs;
        self.chg = true;
        self.wait = None;
        self.done = None;
    }

    /// 이미지를 뗌 (`vhd_img = 0`)
    pub fn detach(&mut self) {
        self.on = false;
        self.secs = 0;
        self.chg = false;
        self.wait = None;
        self.done = None;
    }

    /// 셸이 처리할 요청 (쓰기인가, 섹터). 없으면 `None`
    pub fn request(&self) -> Option<(bool, u32)> {
        self.wait
    }

    /// 걸린 쓰기 요청의 자료
    pub fn write_data(&self) -> &[u8; 512] {
        &self.data
    }

    /// 읽기 요청에 답함
    pub fn complete_read(&mut self, b: &[u8; 512]) {
        if let Some((false, lba)) = self.wait.take() {
            self.data = *b;
            self.done = Some((false, lba, true));
        }
    }

    /// 쓰기 요청에 답함
    pub fn complete_write(&mut self) {
        if let Some((true, lba)) = self.wait.take() {
            self.done = Some((true, lba, true));
        }
    }

    /// 걸린 요청이 실패함 (읽기 `E_DISK`·쓰기 `E_WRERR`)
    pub fn fail(&mut self) {
        if let Some((wr, lba)) = self.wait.take() {
            self.done = Some((wr, lba, false));
        }
    }

    /// 하이퍼콜 쪽: 섹터 하나. 답이 있으면 가져가고, 없으면 요청을 걸고(이미 걸려 있으면 그대로) [`HdRes::Pending`]
    fn sector(&mut self, lba: u32, b: &mut [u8; 512], wr: bool) -> HdRes {
        if lba >= self.secs {
            return HdRes::Err(E_RNF);
        }
        if let Some((w, l, ok)) = self.done
            && w == wr
            && l == lba
        {
            self.done = None;
            if !ok {
                return HdRes::Err(if wr { E_WRERR } else { E_DISK });
            }
            if !wr {
                b.copy_from_slice(&self.data);
            }
            return HdRes::Ok;
        }
        if self.wait != Some((wr, lba)) {
            self.wait = Some((wr, lba));
            self.done = None;
            if wr {
                self.data = *b;
            }
        }
        HdRes::Pending
    }
}

/// A: 드라이브 디스켓의 루트에 DOS 시스템 파일이 있는가. 디스켓이 없으면 참 (예전대로 하드를 뒤에 둠)
fn floppy_has_dos(fdc: &Fdc) -> bool {
    let Some(d) = fdc.drv[0].data.as_deref() else { return true };
    let le = |o: usize| d.get(o..o + 2).map_or(0, |b| usize::from(u16::from_le_bytes([b[0], b[1]])));
    let fats = d.get(16).map_or(0, |&n| usize::from(n));
    let root = (le(14) + fats * le(22)) * 512;
    let ents = le(17).min(512);
    d.get(root..root + ents * 32).is_some_and(|r| r.as_chunks::<32>().0.iter().any(|e| [b"NEXTOR  SYS", b"MSXDOS  SYS", b"MSXDOS2 SYS"].iter().any(|n| e[..11] == n[..])))
}

/// 하이퍼콜이 보는 기계 쪽 (메모리·플로피·매퍼 RAM 크기·Del 키)
pub struct VhdCtx<'a, 'm, 'f> {
    pub mem: &'a mut MemoryMap<'m>,
    pub fdc: &'a mut Fdc<'f>,
    /// 매퍼 RAM 세그먼트(16 KiB) 수 — Nextor 는 6 개 미만이면 DOS1 모드
    pub mseg: u32,
    /// Del 키가 눌려 있는가 (키 매트릭스 8행 3열)
    pub del_held: bool,
}

impl VhdCtx<'_, '_, '_> {
    fn rd(&self, a: u16) -> u8 {
        self.mem.read_table(a)
    }

    fn wr(&mut self, a: u16, v: u8) {
        if !self.mem.wr_special(a) {
            self.mem.write_table(a, v);
        }
    }
}

/// 가상 디스크 장치 상태 (드라이브 문자 표 등, 9.0.23 `vhd_*` 정적 변수)
#[derive(Clone, Debug, Default)]
pub struct Vhd {
    /// Nextor 3.0 용 드라이버인가 (카트리지가 정함)
    pub v3: bool,
    lay_n: usize,
    lay_ok: bool,
    lay_dev: [u8; 8],
    lay_lun: [u8; 8],
    lay_ext: [u8; 8],
    ext: [u8; 8],
    ext_n: usize,
    v3_ready: bool,
    del_latch: bool,
    boot_cfg: bool,
    skiphd: bool,
    fresh: bool,
    fsig: [u32; 2],
    /// 마지막 하이퍼콜 시각 대신: 지금까지 처리한 하이퍼콜 수 (진단)
    pub calls: u32,
    /// 동작음용: 읽고 쓴 섹터 수 (하드 · A:/B: 플로피)
    pub hd_acc: crate::iosnd::Tally,
    pub fd_acc: crate::iosnd::Tally,
    /// 하드 디스크 이미지 길 (`vhd_img`)
    pub img: ImgPort,
    /// 이미지 읽고 쓰기가 아직이라 멈춘 DEV_RW: ((HL, LBA, B, 쓰기), 이미 끝낸 섹터 수) — 같은 호출이 다시 오면 거기서부터 (끝낸 섹터를 다시 요청하지 않음)
    rw_resume: Option<(RwKey, u8)>,
}

impl Vhd {
    /// 전원을 새로 켬 (9.0.23 `vhd_v3_boot_reset`)
    pub fn boot_reset(&mut self) {
        self.v3_ready = false;
        self.lay_ok = false;
        self.del_latch = false;
        self.boot_cfg = false;
        self.skiphd = false;
        self.fresh = true;
    }

    /// 소프트 리셋 (9.0.23 `vhd_lay_soft_reset`): 그 뒤 Del 만 새로 셈
    pub fn soft_reset(&mut self) {
        self.v3_ready = false;
        self.lay_ok = false;
        self.boot_cfg = false;
        self.skiphd = false;
        self.del_latch = false;
        self.fresh = false;
    }

    /// 매 프레임: 부팅 중 Del (플로피 부팅) 을 기억 (9.0.23 `vhd_del_watch`)
    pub fn del_watch(&mut self, del_held: bool) {
        if !self.boot_cfg && del_held {
            self.del_latch = true;
        }
    }

    /// 기록용: (드라이브 표를 만들었나, Del 을 기억하나, 하드를 뒤로 미뤘나, 표의 드라이브 수)
    pub fn boot_state(&self) -> (bool, bool, bool, usize) {
        (self.lay_ok, self.del_latch, self.skiphd, if self.lay_ok { self.lay_n } else { 0 })
    }

    /// 이번 부팅에서 Del 로 하드 배정을 미뤘는가
    pub fn skipped_hd(&self) -> bool {
        self.skiphd
    }

    /// 문자 표의 `drive`(A: = 0) → (안쪽 장치, LUN). 표가 아직 없으면(`None`) 9.0.23 `vhd_dfind` 처럼 옛 배정(C: = 가상 하드 0)을 쓰라는 뜻
    pub fn lay_lookup(&self, drive: usize) -> Option<Option<(u8, u8)>> {
        if !self.lay_ok {
            return None;
        }
        Some((drive < self.lay_n).then(|| (self.lay_dev[drive], self.lay_lun[drive])))
    }

    /// 가상 하드 슬롯 `i`(0~5) 의 드라이브 문자 — 부팅해서 표가 있으면 그 표대로, 아니면 하드가 앞에 오는 기본 배정으로 짐작.
    /// `connected` = 연결된 슬롯인가. 연결 안 된 슬롯 = `None` (메뉴·창에서는 "HD3" 처럼 번호로 부름)
    pub fn letter(&self, i: usize, connected: &[bool; VHD_N]) -> Option<char> {
        if i >= VHD_N || !connected[i] {
            return None;
        }
        if self.lay_ok {
            for k in 0..self.lay_n {
                if self.lay_dev[k] as usize == 2 + i && self.lay_lun[k] == 1 {
                    return Some((b'A' + k as u8) as char);
                }
            }
            if self.skiphd {
                return None; // 이번 부팅에서 뺀 하드
            }
        }
        let n = connected[..i].iter().filter(|&&c| c).count();
        Some((b'A' + n as u8) as char)
    }

    /// 드라이브 문자 배정 (9.0.23 `vhd_lay_build`). 하드를 앞에 두고 그 뒤 플로피, 부팅 중 Del 이면 하드를 플로피 뒤로. `dos1mode` = Nextor 가 DOS1 로 올라옴
    pub fn lay_build(&mut self, dos1mode: bool, ctx: &VhdCtx, host: &dyn VhdHost) {
        let few_segs = ctx.mseg < 6;
        let mut first = [0u8; VHD_N];
        let mut after = [0u8; VHD_N];
        let (mut nf, mut na) = (0usize, 0usize);
        self.skiphd = false;
        if self.img.on {
            // 하드 이미지 = 안쪽 장치 2 (9.0.23: 폴더 가상 하드와는 함께 못 씀 — 이미지가 있으면 폴더는 보지 않음)
            if dos1mode {
                after[na] = 2;
                na += 1;
            } else {
                first[nf] = 2;
                nf += 1;
            }
        } else {
            for i in 0..VHD_N {
                if !host.hd_up(i) {
                    continue;
                }
                let ok1 = host.hd_dos1_ok(i, few_segs);
                if dos1mode && !ok1 {
                    after[na] = 2 + i as u8;
                    na += 1;
                } else {
                    first[nf] = 2 + i as u8;
                    nf += 1;
                }
            }
        }
        self.del_watch(ctx.del_held);
        if (self.del_latch || ctx.del_held) && nf != 0 {
            // Del: 하드 배정을 뒤로 → 플로피 먼저
            self.skiphd = true;
            // 스스로 켜지는 디스켓(게임 — DOS 시스템 파일 없음)은 하드를 이번 부팅에서 아예 뺀다: 하드가 C: 로라도 남아 있으면
            // Nextor 가 그 몫의 메모리를 잡아 게임이 검은 화면에서 멈춘다 (Illusion City, FS-A1GT). DOS 디스켓이면 하드를 뒤에 둔다
            if !floppy_has_dos(ctx.fdc) {
                nf = 0;
                na = 0;
            }
            let mut k = 0;
            while k < nf && na < VHD_N {
                after[na] = first[k];
                na += 1;
                k += 1;
            }
            nf = 0;
        }
        let (mut n, mut ne) = (0usize, 0usize);
        for &f in first.iter().take(nf) {
            self.ext[ne] = f;
            self.lay_ext[n] = ne as u8 + 1;
            self.lay_dev[n] = f;
            self.lay_lun[n] = 1;
            n += 1;
            ne += 1;
        }
        self.ext[ne] = 1; // 플로피 장치: LUN 1 = A 드라이브, LUN 2 = B 드라이브
        self.lay_ext[n] = ne as u8 + 1;
        self.lay_dev[n] = 1;
        self.lay_lun[n] = 1;
        n += 1;
        self.lay_ext[n] = ne as u8 + 1;
        self.lay_dev[n] = 1;
        self.lay_lun[n] = 2;
        n += 1;
        ne += 1;
        let mut k = 0;
        while k < na && n < 8 && ne < 7 {
            self.ext[ne] = after[k];
            self.lay_ext[n] = ne as u8 + 1;
            self.lay_dev[n] = after[k];
            self.lay_lun[n] = 1;
            n += 1;
            ne += 1;
            k += 1;
        }
        self.ext_n = ne;
        self.lay_n = n;
        self.lay_ok = true;
        self.boot_cfg = true;
    }

    fn v3_dos1_init(&mut self, ctx: &VhdCtx, host: &dyn VhdHost) {
        self.v3_ready = true;
        self.lay_build(ctx.mseg < 6, ctx, host);
    }

    /// v3 장치 번호 1~8 (= 문자 순서) → 안쪽 장치·LUN
    fn v3_map(&mut self, d: u8, ctx: &VhdCtx, host: &dyn VhdHost) -> Option<(u8, u8)> {
        if !self.v3_ready {
            self.v3_dos1_init(ctx, host);
        }
        if d < 1 || d as usize > self.lay_n {
            return None;
        }
        Some((self.lay_dev[d as usize - 1], self.lay_lun[d as usize - 1]))
    }

    /// v2: Nextor 가 아는 장치 번호 → 안쪽 장치 번호 (없으면 0)
    fn ext_to_int(&mut self, d: u8, ctx: &VhdCtx, host: &dyn VhdHost) -> u8 {
        if !self.lay_ok {
            self.lay_build(false, ctx, host);
        }
        if d >= 1 && d as usize <= self.ext_n {
            self.ext[d as usize - 1]
        } else {
            0
        }
    }

    /// v2 DOS1 모드 부팅: C 번째 드라이브 (A: = 0) → 바깥 장치·LUN
    fn drive_map(&self, c: u8) -> Option<(u8, u8)> {
        if !self.lay_ok || c as usize >= self.lay_n {
            return None;
        }
        Some((self.lay_ext[c as usize], self.lay_lun[c as usize]))
    }

    fn dev_ok(&self, dev: u8, lun: u8, host: &dyn VhdHost) -> bool {
        if dev == 1 {
            return lun == 1 || lun == 2;
        }
        if self.img.on && dev == 2 {
            return lun == 1; // 하드 디스크 이미지 = 장치 2 (C:)
        }
        (2..=7).contains(&dev) && lun == 1 && host.hd_up(dev as usize - 2)
    }

    /// 플로피가 1대인 기종의 원래 디스크 ROM 은 B: 를 A: 와 같은 한 드라이브로 다룸 — B: 에 디스크가 없고 A: 에 있으면 A: 를 읽음 (9.0.23 8.0.167)
    fn floppy_index(lun: u8, ctx: &VhdCtx) -> usize {
        if lun == 2 && !Self::disk_present(ctx, 1) && Self::disk_present(ctx, 0) && ctx.fdc.ndrives == 1 {
            0
        } else {
            lun.saturating_sub(1) as usize
        }
    }

    fn disk_present(ctx: &VhdCtx, d: usize) -> bool {
        ctx.fdc.drv[d].data.is_some() && ctx.fdc.drv[d].size > 0
    }

    fn secs(&self, dev: u8, lun: u8, ctx: &VhdCtx, host: &dyn VhdHost) -> u32 {
        if dev == 1 {
            let d = Self::floppy_index(lun, ctx);
            return if Self::disk_present(ctx, d) { ctx.fdc.drv[d].size / 512 } else { 0 };
        }
        if self.img.on && dev == 2 {
            return self.img.secs;
        }
        host.hd_total(dev as usize - 2)
    }

    #[allow(clippy::too_many_arguments)]
    fn sector(&mut self, dev: u8, lun: u8, lba: u32, b: &mut [u8; 512], wr: bool, ctx: &mut VhdCtx, host: &mut dyn VhdHost) -> HdRes {
        if dev == 1 {
            self.fd_acc.add();
            let d = Self::floppy_index(lun, ctx);
            if !Self::disk_present(ctx, d) {
                return HdRes::Err(E_NRDY);
            }
            let size = ctx.fdc.drv[d].size;
            if u64::from(lba) * 512 + 512 > u64::from(size) {
                return HdRes::Err(E_RNF);
            }
            let o = lba as usize * 512;
            let drv = &mut ctx.fdc.drv[d];
            if !wr {
                if let Some(data) = drv.data.as_deref() {
                    if o + 512 > data.len() {
                        return HdRes::Err(E_RNF);
                    }
                    b.copy_from_slice(&data[o..o + 512]);
                }
                return HdRes::Ok;
            }
            if drv.wp {
                return HdRes::Err(E_WPROT);
            }
            if let Some(data) = drv.data.as_deref_mut() {
                if o + 512 > data.len() {
                    return HdRes::Err(E_RNF);
                }
                data[o..o + 512].copy_from_slice(b);
            }
            drv.mark_changed(lba * 512, 512);
            return HdRes::Ok;
        }
        self.hd_acc.add();
        if self.img.on && dev == 2 {
            return self.img.sector(lba, b, wr);
        }
        let i = dev as usize - 2;
        if lba >= host.hd_total(i) {
            return HdRes::Err(E_RNF);
        }
        if !wr {
            match host.hd_read(i, lba, b) {
                HdRes::Err(_) => HdRes::Err(E_DISK),
                r => r,
            }
        } else {
            match host.hd_write(i, lba, b) {
                HdRes::Err(_) => HdRes::Err(E_WRERR),
                r => r,
            }
        }
    }

    /// 장치 상태: 0 없음, 1 그대로, 2 바뀜 (v2 DEV_STATUS, v3 DEV_QUERY 2)
    fn dev_status(&mut self, dev: u8, lun: u8, ctx: &VhdCtx, host: &mut dyn VhdHost) -> u8 {
        if !self.dev_ok(dev, lun, host) {
            return 0;
        }
        if dev == 1 {
            // 플로피: 넣은 이미지가 바뀌었는가
            let d = Self::floppy_index(lun, ctx);
            let mut sg = 0u32;
            if Self::disk_present(ctx, d) {
                sg = 2166136261u32 ^ ctx.fdc.drv[d].size;
                if let Some(data) = ctx.fdc.drv[d].data.as_deref() {
                    for &q in data.iter().take(512) {
                        sg = (sg ^ u32::from(q)).wrapping_mul(16777619);
                    }
                }
                sg |= 1;
            }
            let li = (lun as usize).saturating_sub(1).min(1); // 바뀜 표시는 LUN(A·B)마다 따로
            let r = if sg != self.fsig[li] { 2 } else { 1 };
            self.fsig[li] = sg;
            return r;
        }
        if self.img.on && dev == 2 {
            return if core::mem::take(&mut self.img.chg) { 2 } else { 1 };
        }
        if host.hd_take_changed(dev as usize - 2) {
            2
        } else {
            1
        }
    }

    /// 하이퍼콜 한 번 (포트 3Ah~3Fh 에 `OUT` 한 직후). 끝났으면 `true`, 호스트 읽기가 아직이면 `false` (레지스터·상태는 그대로 — 같은 호출을 나중에 다시)
    pub fn call(&mut self, port: u8, cpu: &mut Z80, ctx: &mut VhdCtx, host: &mut dyn VhdHost) -> bool {
        let mut a = (cpu.af >> 8) as u8;
        let b = (cpu.bc >> 8) as u8;
        let mut c = cpu.bc as u8;
        let mut hl = cpu.hl;
        let de = cpu.de;
        let set_a = |cpu: &mut Z80, v: u8| cpu.af = (cpu.af & 0x00FF) | u16::from(v) << 8;
        let set_b = |cpu: &mut Z80, v: u8| cpu.bc = (cpu.bc & 0x00FF) | u16::from(v) << 8;
        match port {
            0x3A => {
                // DRV_INIT: 첫 번째(A=0) = 새 부팅 → 문자 표를 다시 만듦
                if a == 0 && !self.v3 {
                    self.lay_ok = false;
                    self.boot_cfg = false;
                    if self.fresh {
                        self.fresh = false;
                    } else {
                        self.del_latch = false;
                    }
                }
            }
            0x3B => {
                // DRV_CONFIG (v2 전용. v3 의 DRIVER_QUERY 는 드라이버 Z80 코드가 처리)
                if a == 1 {
                    self.lay_build(b == 1, ctx, host); // 8.7.40: 하드 먼저, 부팅 중 Del 이면 플로피 먼저. b == 1 이면 Nextor 가 DOS1 모드
                    set_a(cpu, 0);
                    set_b(cpu, self.lay_n as u8);
                } else if a == 2 {
                    // C 번째 드라이브 → 장치·LUN
                    if let Some((dev, lun)) = self.drive_map(c) {
                        set_a(cpu, 0);
                        cpu.bc = u16::from(dev) << 8 | u16::from(lun);
                    } else {
                        set_a(cpu, 1);
                    }
                } else {
                    set_a(cpu, 1);
                }
            }
            0x3C => {
                // DEV_RW
                let wr = cpu.af & 1 != 0;
                if !self.v3 {
                    a = self.ext_to_int(a, ctx, host); // 8.7.40 v2: Nextor 가 아는 장치 번호 → 안쪽 번호
                } else {
                    // 8.6.6 v3: A = 장치 번호 1~8, C 는 미디어 바이트(쓰지 않음)
                    match self.v3_map(a, ctx, host) {
                        Some((dv, ln)) => {
                            a = dv;
                            c = ln;
                        }
                        None => {
                            set_a(cpu, E_IDEVL);
                            set_b(cpu, 0);
                            return true;
                        }
                    }
                }
                if !self.dev_ok(a, c, host) {
                    set_a(cpu, E_IDEVL);
                    set_b(cpu, 0);
                    return true;
                }
                let mut lba = u32::from(ctx.rd(de)) | u32::from(ctx.rd(de.wrapping_add(1))) << 8 | u32::from(ctx.rd(de.wrapping_add(2))) << 16 | u32::from(ctx.rd(de.wrapping_add(3))) << 24;
                let mut sec = [0u8; 512];
                let (mut done, mut err) = (0u8, E_OK);
                // 하드 이미지·폴더 볼륨은 USB 읽기가 아직일 수 있으므로(`Pending`), 같은 호출이 다시 오면 끝낸 섹터는 건너뛰고 거기서부터 (그렇지 않으면 섹터 수만큼 되풀이가 쌓임)
                let key = (hl, lba, b, wr, a);
                if let Some((k, d)) = self.rw_resume.take()
                    && k == key
                {
                    done = d;
                    hl = hl.wrapping_add(512 * u16::from(d));
                    lba = lba.wrapping_add(u32::from(d));
                }
                while done < b {
                    if wr {
                        for (i, s) in sec.iter_mut().enumerate() {
                            *s = ctx.rd(hl.wrapping_add(i as u16));
                        }
                    }
                    match self.sector(a, c, lba, &mut sec, wr, ctx, host) {
                        HdRes::Ok => {}
                        HdRes::Err(e) => {
                            err = e;
                            break;
                        }
                        HdRes::Pending => {
                            self.rw_resume = Some((key, done));
                            return false;
                        }
                    }
                    if !wr {
                        for (i, &s) in sec.iter().enumerate() {
                            ctx.wr(hl.wrapping_add(i as u16), s);
                        }
                    }
                    hl = hl.wrapping_add(512);
                    done += 1;
                    lba = lba.wrapping_add(1);
                }
                set_a(cpu, err);
                set_b(cpu, done);
            }
            0x3D => {
                // DEV_INFO (v2) / DEVICE_QUERY (v3)
                if self.v3 {
                    // 8.6.6 DEVICE_QUERY: A 질문, B 하위, C 장치 번호, HL 버퍼. 결과 A: 0 OK, 2 없는 장치, FF 구현 안 함
                    if a == 8 || !(1..=7).contains(&a) {
                        set_a(cpu, 0xFF);
                        return true;
                    }
                    let Some((dev, lun)) = self.v3_map(c, ctx, host) else {
                        set_a(cpu, 2);
                        return true;
                    };
                    if !self.dev_ok(dev, lun, host) {
                        set_a(cpu, 2); // INVALID_DEVICE
                        return true;
                    }
                    set_a(cpu, 0xFF);
                    if a == 2 {
                        // 장치 정보 12바이트: 종류 0(블록)·섹터 크기·섹터 수 4바이트·플래그·실린더·헤드·트랙당 섹터 (HL=0 이면 코드만)
                        let n = self.secs(dev, lun, ctx, host);
                        let t = [0, 0x00, 0x02, n as u8, (n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, if dev == 1 { 0x05 } else { 0x00 }, 0, 0, 0, 0];
                        if hl != 0 {
                            for (i, &x) in t.iter().enumerate() {
                                ctx.wr(hl.wrapping_add(i as u16), x);
                            }
                        }
                        set_a(cpu, 0);
                    } else if a == 3 {
                        set_a(cpu, 0);
                        let s = self.dev_status(dev, lun, ctx, host);
                        set_b(cpu, s); // 매체 바뀜 상태: 0 없음, 1 그대로, 2 바뀜
                    } else if a == 4 {
                        set_a(cpu, 0);
                        let w = if dev == 1 {
                            u8::from(Self::disk_present(ctx, Self::floppy_index(lun, ctx)))
                        } else {
                            1
                        };
                        set_b(cpu, w); // 쓸 수 있는가 (플로피는 디스크가 들어 있을 때)
                    }
                    return true;
                }
                let a2 = self.ext_to_int(a, ctx, host); // 8.7.40 v2: 바깥 장치 번호 → 안쪽
                if !(1..=7).contains(&a2) || (a2 >= 2 && !host.hd_up(a2 as usize - 2) && !(self.img.on && a2 == 2)) || b != 0 {
                    set_a(cpu, 1);
                    return true;
                }
                ctx.wr(hl, if a2 == 1 { 2 } else { 1 });
                ctx.wr(hl.wrapping_add(1), 0);
                set_a(cpu, 0);
            }
            0x3E => {
                // DEV_STATUS: 0 없음, 1 그대로, 2 바뀜
                let dev = if self.v3 { a } else { self.ext_to_int(a, ctx, host) };
                let s = self.dev_status(dev, if b != 0 { b } else { 1 }, ctx, host);
                set_a(cpu, s);
            }
            0x3F => {
                // LUN_INFO: 12바이트
                if !self.v3 {
                    a = self.ext_to_int(a, ctx, host);
                }
                if !self.dev_ok(a, b, host) {
                    set_a(cpu, 1);
                    return true;
                }
                let n = self.secs(a, b, ctx, host);
                let t = [0, 0x00, 0x02, n as u8, (n >> 8) as u8, (n >> 16) as u8, (n >> 24) as u8, if a == 1 { 0x05 } else { 0x00 }, 0, 0, 0, 0]; // 블록 장치, 섹터 512 / 플로피: 빼고 넣는 매체 + 플로피
                for (i, &x) in t.iter().enumerate() {
                    ctx.wr(hl.wrapping_add(i as u16), x);
                }
                set_a(cpu, 0);
            }
            _ => {}
        }
        self.calls = self.calls.wrapping_add(1);
        true
    }
}

// ---------------------------------------------------------------------------------------------------------------------
// Nextor 롬 → 가상 디스크 롬 (9.0.23 `vhd_build_rom_ex` 와 손질 3종)

/// 커널 손질 선택 (x86msx.ini 의 `NextorPatch`, 기본 0 = 원본 모드): 비트 0 = FAT16 에서 _RDABS 허용, 비트 1 = 남의 부팅 훅이 있으면 INIT 양보, 비트 2 = 부팅 글
pub const PATCH_RDABS: u8 = 1;
pub const PATCH_YIELD: u8 = 2;
pub const PATCH_MSG: u8 = 4;

const NEXTOR_RAMMOD_OFFSET: usize = 0x100; // 뱅크 자리 → 돌 때 RAM 주소
const NEXTOR_STUB_AT: usize = 0x3FC0; // 읽기검사 스텁 자리 (뱅크 끝의 0 채움)
const VHD_YIELD_AT: usize = 0x3512; // 뱅크 0 안 위치 (보이는 주소 7512h)
const VHD_YIELD_LEN: usize = 13;
const VHD_RELAY_AT: usize = 0x3FD4; // CHGBNK(3FD0h, 4바이트) 바로 뒤 빈자리 (0x2C 바이트)
const BANK: usize = 16384;

fn bank_has_rdabs_block(q: &[u8]) -> bool {
    q[0] == 0xFD && q[1] == 0xCB && q[3] == 0x6E && q[4] == 0x20 && q[6] == 0xE5 && q[7] == 0x11 && q[10] == 0x19 && q[11] == 0xCB && q[12] == 0x46 && q[13] == 0xE1 && q[14] == 0x20 && q[16] == 0x1E && q[17] == 0xF6
}

/// 8.0.168 Nextor 커널 손질: FAT16 하드에서 절대 섹터 읽기(_RDABS 2Fh) 허용. 손질한 뱅크면 1
fn patch_rdabs_fat16(bank: &mut [u8]) -> u32 {
    if bank[NEXTOR_STUB_AT..NEXTOR_STUB_AT + 16].iter().any(|&x| x != 0) {
        return 0;
    }
    for i in 0..=(NEXTOR_STUB_AT - 18) {
        if !bank_has_rdabs_block(&bank[i..i + 18]) {
            continue;
        }
        let flags_offset = bank[i + 2];
        let stub_ram = (NEXTOR_STUB_AT - NEXTOR_RAMMOD_OFFSET) as u16;
        let jump_target = (6 + i32::from(bank[i + 5] as i8)) as u16; // 원래 jr nz 의 목적지 (q 기준)
        let stub = [0xFD, 0x7E, flags_offset, 0xE6, 0x21, 0xC9]; // ld a,(iy+RW_FLAGS) / and RFM_D2|RFM_RD / ret
        bank[NEXTOR_STUB_AT..NEXTOR_STUB_AT + 6].copy_from_slice(&stub);
        bank[i] = 0xCD;
        bank[i + 1] = stub_ram as u8;
        bank[i + 2] = (stub_ram >> 8) as u8;
        bank[i + 3] = 0x20;
        bank[i + 4] = jump_target.wrapping_sub(5) as u8;
        bank[i + 5] = 0x00;
        return 1;
    }
    0
}

/// 8.3.0 다른 롬이 먼저 부팅 훅을 걸어 두었으면 Nextor 는 이번 부팅에서 INIT 을 하지 않고 물러난다. 손질했으면 1
fn patch_init_yield(bank0: &mut [u8]) -> u32 {
    let init = usize::from(bank0[2]) | usize::from(bank0[3]) << 8;
    if bank0[0] != b'A' || bank0[1] != b'B' || init < 0x4000 || init + 7 > 0x8000 {
        return 0;
    }
    let ip = init - 0x4000;
    if bank0[ip] != 0xAF || bank0[ip + 1] != 0xCD || bank0[ip + 4] != 0xC3 {
        return 0; // xor a / call 릴레이 / jp 본체
    }
    if bank0[VHD_YIELD_AT..VHD_YIELD_AT + VHD_YIELD_LEN].iter().any(|&x| x != 0) {
        return 0;
    }
    let code = [
        0x3A, 0xCB, 0xFE, // ld a,(FECBh)
        0xFE, 0xF7, // cp F7h (이미 남의 훅이 있나)
        0xC8, // ret z (있음: 이번 부팅은 물러남)
        0xAF, // xor a (원래 첫 명령)
        0xCD, bank0[ip + 2], bank0[ip + 3], // call 릴레이 (원래 둘째 명령)
        0xC3, bank0[ip + 5], bank0[ip + 6], // jp 본체 (원래 셋째 명령)
    ];
    bank0[VHD_YIELD_AT..VHD_YIELD_AT + VHD_YIELD_LEN].copy_from_slice(&code);
    let keep_at = (0x4000 + VHD_YIELD_AT) as u16;
    bank0[ip] = 0xC3;
    bank0[ip + 1] = keep_at as u8;
    bank0[ip + 2] = (keep_at >> 8) as u8;
    bank0[ip + 3] = 0x00; // INIT 맨 앞 → jp 확인 루틴
    1
}

/// 8.0.237 부팅 글 "X86MSX Virtual HD ..." — 글 찍는 루틴을 드라이버 뱅크 4200h 에 넣고, 커널 뱅크 0 의 INIT 머리를 뱅크 끝 빈자리의 작은 중계 코드로 바꿈
fn add_boot_message(kernel_bank0: &mut [u8], driver_bank: &mut [u8], driver_bank_no: u8, v3: bool) {
    let msg: &[u8] = if v3 { &tab::X86VHD3_MSG } else { &tab::X86VHD_MSG };
    let mlen = msg.len();
    let dlen = if v3 { VHD_DRV3.len() } else { VHD_DRV.len() };
    let chgbnk: u16 = 0x4000 + 0x3FD0;
    let init_orig = u16::from(kernel_bank0[2]) | u16::from(kernel_bank0[3]) << 8;
    if kernel_bank0[0] != b'A' || kernel_bank0[1] != b'B' || !(0x4000..0x8000).contains(&init_orig) {
        return; // 롬 머리가 낯설면 손대지 않음
    }
    if tab::X86VHD_MSG_AT + mlen > 0x3FD0 || 0x100 + dlen > tab::X86VHD_MSG_AT {
        return;
    }
    let msg_at = (0x4000 + tab::X86VHD_MSG_AT) as u16;
    let relay = [
        0xCD, init_orig as u8, (init_orig >> 8) as u8, // call 원래 INIT
        0x3E, driver_bank_no, 0xCD, chgbnk as u8, (chgbnk >> 8) as u8, // ld a,드라이버뱅크 / call CHGBNK
        0xCD, msg_at as u8, (msg_at >> 8) as u8, // call 글 찍기
        0xAF, 0xCD, chgbnk as u8, (chgbnk >> 8) as u8, // xor a / call CHGBNK (뱅크 0)
        0xC9, // ret
    ];
    for i in 0..relay.len() {
        if kernel_bank0[VHD_RELAY_AT + i] != 0xFF || driver_bank[VHD_RELAY_AT + i] != 0xFF {
            return;
        }
    }
    driver_bank[tab::X86VHD_MSG_AT..tab::X86VHD_MSG_AT + mlen].copy_from_slice(msg);
    kernel_bank0[VHD_RELAY_AT..VHD_RELAY_AT + relay.len()].copy_from_slice(&relay);
    driver_bank[VHD_RELAY_AT..VHD_RELAY_AT + relay.len()].copy_from_slice(&relay);
    kernel_bank0[2] = (0x4000 + VHD_RELAY_AT) as u8;
    kernel_bank0[3] = ((0x4000 + VHD_RELAY_AT) >> 8) as u8;
    driver_bank[2] = kernel_bank0[2];
    driver_bank[3] = kernel_bank0[3];
}

/// 롬 만들기 결과: 새 크기와 진단 값(손질한 커널 뱅크 수·INIT 양보 손질 여부)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct BuildInfo {
    pub size: usize,
    pub rdabs_patched: u32,
    pub init_yield_patched: u32,
}

/// Nextor 커널의 후크 설치(뱅크 0 `4E16h`): `F7h`(RST 30h) 를 **먼저** 쓰고 슬롯·주소를 인터럽트 켠 채 이어 씀
const HOOK_F7_FIRST: [u8; 15] = [0x36, 0xF7, 0x23, 0x3A, 0x48, 0xF3, 0x77, 0x23, 0x73, 0x23, 0x72, 0x23, 0x36, 0xC9, 0xC9];
/// 같은 길이로 `F7h` 를 **마지막**에: 그 전까지 후크 첫 바이트는 옛 `C9h`(RET) 그대로. 다섯째 바이트는 이미 `C9h`(후크 끝), 부른 쪽은 모두 HL 을 새로 넣음
const HOOK_F7_LAST: [u8; 15] = [0x23, 0x3A, 0x48, 0xF3, 0x77, 0x23, 0x73, 0x23, 0x72, 0x2B, 0x2B, 0x2B, 0x36, 0xF7, 0xC9];

/// 후크를 반만 쓴 때 VBLANK 가 들어오면 엉뚱한 슬롯으로 뛰어 멈춤 (가상 하드 슬롯 2-3 + Del 부팅, 2026-12-16 실기·재현)
fn patch_hook_order(bank0: &mut [u8]) {
    if let Some(i) = bank0.windows(HOOK_F7_FIRST.len()).position(|w| w == HOOK_F7_FIRST) {
        bank0[i..i + HOOK_F7_LAST.len()].copy_from_slice(&HOOK_F7_LAST);
    }
}

/// Nextor 롬(또는 base.dat) → 가상 디스크 롬 (9.0.23 `vhd_build_rom_ex`): 커널 뱅크 K 개 + X86MSX 드라이버 뱅크 1 개. `b[..size]` = 입력, 결과 크기는 `(K+1) * 16384`
/// (`b` 는 그만큼 들어갈 자리가 있어야 함). `v3` = Nextor 3.0, `patch_mask` = [`PATCH_RDABS`]|[`PATCH_YIELD`]|[`PATCH_MSG`].
/// 이미 만들어진 롬(뱅크 K 에 이 판 드라이버가 그대로 있음)이면 그대로 쓴다. Nextor 롬이 아니면 `None`
pub fn build_rom(b: &mut [u8], size: usize, v3: bool, patch_mask: u8) -> Option<BuildInfo> {
    let n = size.min(b.len());
    let k = if n >= BANK { usize::from(b[0xFE]) } else { 0 };
    if !(2..=30).contains(&k) || k * BANK > n {
        return None;
    }
    for kk in 0..k {
        if usize::from(b[kk * BANK + 0xFF]) != kk || usize::from(b[kk * BANK + 0xFE]) != k {
            return None; // Nextor 뱅크 머리
        }
    }
    patch_hook_order(&mut b[..BANK]); // 이미 만들어진 롬에도
    let drv: &[u8] = if v3 { &VHD_DRV3 } else { &VHD_DRV };
    // 8.7.7: 이미 만들어진 롬이면 그대로 씀 (이 판 드라이버가 그대로 있어야 함)
    if n == (k + 1) * BANK && b[k * BANK + 0x100..k * BANK + 0x100 + drv.len()] == *drv {
        return Some(BuildInfo { size: n, rdabs_patched: 0, init_yield_patched: 0 });
    }
    if b.len() < (k + 1) * BANK {
        return None;
    }
    let chg = [0x32, 0x00, 0x60, 0xC9]; // CHGBNK: LD (6000h),A / RET
    let sunrise: [u8; 32] = [
        0xC5, 0xCB, 0x3F, 0xCB, 0x10, 0xCB, 0x3F, 0xCB, 0x10, 0xCB, 0x3F, 0xCB, 0x10, 0xCB, 0x3F, 0xCB, 0x10, 0xCB, 0x3F, 0xCB, 0x10, 0x78, 0xC1, 0x07, 0x07, 0x07, 0xE6, 0xF8, 0x32, 0x04, 0x41, 0xC9,
    ];
    let mut rdabs = 0u32;
    for kk in 0..k {
        let bk = &mut b[kk * BANK..(kk + 1) * BANK];
        for i in 0..(0x3FD0 - 32 + 1) {
            // Sunrise IDE 롬이면 안쪽 사본도
            if bk[i] == 0xC5 && bk[i..i + 32] == sunrise {
                bk[i..i + 4].copy_from_slice(&chg);
                bk[i + 4..i + 32].fill(0);
            }
        }
        if patch_mask & PATCH_RDABS != 0 {
            rdabs += patch_rdabs_fat16(bk); // 8.0.168: FAT16 에서 _RDABS 허용 (맞는 뱅크 하나에서만 바뀜)
        }
        bk[0x3FD0..0x3FD4].copy_from_slice(&chg);
        bk[0x3FD4..0x3FD4 + 0x2C].fill(0xFF);
    }
    let (kern, rest) = b.split_at_mut(k * BANK);
    let d = &mut rest[..BANK];
    d[..0x100].copy_from_slice(&kern[..0x100]); // 페이지 0 코드는 뱅크 0 과 같게
    d[0xFF] = k as u8;
    d[0x100..].fill(0xFF);
    d[0x100..0x100 + drv.len()].copy_from_slice(drv);
    d[0x3FD0..0x3FD4].copy_from_slice(&chg);
    let y = if patch_mask & PATCH_YIELD != 0 { patch_init_yield(&mut kern[..BANK]) } else { 0 }; // 8.3.0: 부팅 글 손질이 INIT 앞을 바꾸므로 그 앞에서
    if patch_mask & PATCH_MSG != 0 {
        add_boot_message(&mut kern[..BANK], d, k as u8, v3);
    }
    Some(BuildInfo { size: (k + 1) * BANK, rdabs_patched: rdabs, init_yield_patched: y })
}

/// 파일이 Nextor 롬(또는 base.dat)인가 (9.0.23 `is_nextor_rom`)
pub fn is_nextor_rom(b: &[u8]) -> bool {
    let n = b.len();
    let k = if n >= 32768 { usize::from(b[0xFE]) } else { 0 };
    if !(2..=30).contains(&k) || k * BANK > n {
        return false;
    }
    for kk in 0..k {
        if usize::from(b[kk * BANK + 0xFF]) != kk {
            return false;
        }
    }
    b[0] == b'A' && b[1] == b'B'
}

// ---------------------------------------------------------------------------------------------------------------------
// 설정: 폴더의 X86MSX.VHD 와 용량 목록

/// 가상 하드 폴더의 설정 파일 이름 (MSX 쪽에는 보이지 않음)
pub const VHD_CFG: &str = "X86MSX.VHD";

/// 설정 파일 글 → (용량 MB, 형식 0~3). 9.0.23 `vhd_cfg_read` (읽을 수 있는 건 앞 127 바이트까지 — 그보다 큰 파일은 부르는 쪽이 '하드 폴더 아님'으로,
/// 훑기는 C 글처럼 첫 NUL 에서 멈춤)
pub fn cfg_parse(text: &[u8]) -> (u32, i32) {
    let t = &text[..text.len().min(127)];
    let t = &t[..t.iter().position(|&c| c == 0).unwrap_or(t.len())];
    let (mut m, mut k) = (32i64, 0i64);
    for i in 0..t.len() {
        if t[i..].starts_with(b"Size=") {
            m = ini_long(&t[i + 5..]);
        }
        if t[i..].starts_with(b"Format=") {
            k = ini_long(&t[i + 7..]);
        }
    }
    let mb = if (1..=4095).contains(&m) { m as u32 } else { 32 };
    let kind = if (0..=3).contains(&k) { k as i32 } else { 0 };
    (mb, kind)
}

/// 설정 파일 글 만들기 (`Size=용량\r\nFormat=형식\r\n`). 돌려주는 값 = 쓴 바이트 수
pub fn cfg_render(mb: u32, kind: i32, out: &mut [u8; 64]) -> usize {
    fn put(out: &mut [u8; 64], n: &mut usize, s: &[u8]) {
        for &c in s {
            if *n < 64 {
                out[*n] = c;
                *n += 1;
            }
        }
    }
    fn put_num(out: &mut [u8; 64], n: &mut usize, v: u32) {
        let mut t = [0u8; 10];
        let mut l = 0;
        let mut x = v;
        loop {
            t[l] = b'0' + (x % 10) as u8;
            l += 1;
            x /= 10;
            if x == 0 {
                break;
            }
        }
        t[..l].reverse();
        put(out, n, &t[..l]);
    }
    let mut n = 0;
    put(out, &mut n, b"Size=");
    put_num(out, &mut n, mb);
    put(out, &mut n, b"\r\nFormat=");
    put_num(out, &mut n, kind.max(0) as u32);
    put(out, &mut n, b"\r\n");
    n
}

/// C 의 `ini_long` 과 같게: 앞의 `-` 와 십진수 (공백을 건너뛰지 않고, 숫자가 없으면 0)
pub fn ini_long(s: &[u8]) -> i64 {
    let mut i = 0;
    let neg = !s.is_empty() && s[0] == b'-';
    if neg {
        i += 1;
    }
    let mut v: i64 = 0;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v.saturating_mul(10).saturating_add(i64::from(s[i] - b'0'));
        i += 1;
    }
    if neg {
        -v
    } else {
        v
    }
}

/// 용량 목록 (MB) — 가상 하드 폴더 창의 빠른 단추 (9.0.23 `vw_sizes`)
pub const SIZES: [u16; 22] = [1, 2, 4, 8, 15, 16, 24, 32, 48, 64, 100, 128, 200, 256, 500, 512, 1000, 1024, 2000, 2047, 3000, 4095];

/// 필요한 MB 에 여유 1/8 을 더한 것보다 큰 가장 작은 용량 (없으면 0). 클러스터가 커지면 낭비도 늘어서 여유를 둠 (9.0.23 `vhd_suggest_mb`)
pub fn suggest_mb(need_mb: u32) -> u32 {
    let want = need_mb + need_mb / 8 + 1;
    SIZES.iter().map(|&s| u32::from(s)).find(|&s| s >= want).unwrap_or(0)
}


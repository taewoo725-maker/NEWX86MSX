// made in Kim.T.W. 수정일 : 2026-12-07
//! 카트리지 관련 파일 길 (껍데기 쪽): `Databases\` 읽기(롬 DB), zip 안 롬 꺼내기, `SRAM\` 읽고 쓰기.
//! 순수한 부분은 `shell::cartdb`·`shell::sramfile`·`msx_core::{romdb, zipx, persist}` 에 있고 여기서는 펌웨어·USB 서비스 길만 잇는다.

use crate::usbmenu::{self, Vol};
use hal::BspToken;
use msx_core::machine::Machine;
use msx_core::msx::Msx;
use msx_core::romdb::Dbs;
use shell::sramfile::{IMG_BYTES, Io, Sram, Src};

/// 읽어 둔 롬 DB 파일들 (9.0.23 `romdb_load`: `Databases\msxromdb.xml`·`msxsysromdb.xml`·`x86msx_romdb.bin`, 사용자 DB `x86msx_user_roms.txt`)
#[derive(Clone, Copy, Default)]
pub struct LoadedDbs {
    pub xml: &'static [u8],
    pub sys: &'static [u8],
    pub bin: &'static [u8],
    pub usr: &'static [u8],
}

impl LoadedDbs {
    /// `msx_core::romdb` 가 받는 꼴
    pub fn dbs(&self) -> Dbs<'static> {
        Dbs {
            xml: self.xml,
            sys: self.sys,
            bin: self.bin,
        }
    }
}

/// 9.0.23 버퍼 크기: 기종 DB 256 KiB, 이진 DB 256 KiB, 사용자 DB 16 KiB. XML 은 게임 정보를 함께 적어 크다 (`shell::gamedb`)
const XML_MAX: usize = shell::gamedb::MAX;
const SYS_MAX: usize = 256 << 10;
const BIN_MAX: usize = 256 << 10;
const USR_MAX: usize = 16 << 10;

/// 볼륨(넘겨받은 USB 또는 펌웨어 볼륨)에서 DB 파일들을 읽는다. 없는 파일은 빈 조각 (그러면 서명 추정만)
pub fn load_dbs(t: &BspToken, st: &mut dyn Vol, tsc_hz: u64) -> LoadedDbs {
    let mut out = LoadedDbs::default();
    let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false) else {
        return out;
    };
    let mut get = |path: &str, max: usize| -> &'static [u8] {
        let Some(buf) = hal::uefi::alloc_pages(t, max, false) else {
            return &[];
        };
        match usbmenu::read_path(st, tsc_hz, scr, path, buf) {
            Some(n) => {
                let b: &'static [u8] = buf;
                &b[..n]
            }
            None => &[],
        }
    };
    out.xml = get("Databases/msxromdb.xml", XML_MAX - 1);
    out.sys = get("Databases/msxsysromdb.xml", SYS_MAX - 1);
    out.bin = get("Databases/x86msx_romdb.bin", BIN_MAX);
    out.usr = get("Databases/x86msx_user_roms.txt", USR_MAX - 1);
    out
}

/// 읽어 둔 묶음(zip·7z·lzh…, `crate::arcio`)의 롬을 `cart_buf` 에 푼다 (9.0.23 `read_rom_file` 의 zip 쪽: 롬 확장자 `rom|mx1|mx2|ri` 의 `nth` 번째,
/// 없으면 확장자와 상관없이 첫 파일). 풀린 크기. 안 열리면 `None`
pub fn rom_from_arc(a: &mut crate::arcio::Arc, nth: usize, cart_buf: &mut [u8]) -> Option<usize> {
    match a.extract_nth(shell::menu::ARC_ROM, nth, cart_buf) {
        Err(msx_core::zipx::ZipError::None) => a.extract("", cart_buf),
        r => r,
    }
    .ok()
    .filter(|&n| n > 0)
}

/// `SRAM\` 읽고 쓰기 길 (`shell::sramfile::Io`): 넘겨받은 USB·펌웨어 볼륨 어느 쪽이든 읽고 쓴다 (쓰기는 옵트인 없이 기본 — 실패는 화면 알림 띠로)
pub struct VolIo<'a> {
    pub st: &'a mut dyn Vol,
    pub tsc_hz: u64,
    pub scratch: &'a mut [u8],
    /// 쓰기를 걸어만 둘 자리 (넘겨받은 USB 일 때만; `None` = 끝까지 기다림)
    pub post: Option<&'a mut Pending>,
}

/// 걸어 둔 SRAM 저장의 파일 경로 (실패 알림용)
pub struct Pending {
    path: [u8; io_svc::PATH_MAX],
    len: usize,
    /// 방금 건 쓰기가 있음 ([`SramCtl::tick`] 이 어느 자리인지 적고 지움)
    posted: bool,
    /// 걸려 있는 쓰기의 자리 (`Some(None)` = 펌웨어 SRAM)
    which: Option<Option<usize>>,
}

impl Io for VolIo<'_> {
    fn size(&mut self, path: &str) -> Option<usize> {
        usbmenu::size_path(self.st, self.tsc_hz, self.scratch, path).map(|s| s as usize)
    }
    fn read(&mut self, path: &str, dst: &mut [u8]) -> Option<usize> {
        usbmenu::read_path(self.st, self.tsc_hz, self.scratch, path, dst)
    }
    fn read_head(&mut self, path: &str, dst: &mut [u8]) -> Option<usize> {
        usbmenu::read_path_head(self.st, self.tsc_hz, self.scratch, path, dst)
    }
    fn write(&mut self, path: &str, data: &[u8]) -> bool {
        let (hz, scr) = (self.tsc_hz, &mut *self.scratch);
        let from = hal::time::tsc();
        // 게임 중의 저장은 걸어만 두고 돌아온다 (MSX 가 서지 않게) — 결과는 `SramCtl::collect`
        let (r, how) = match (self.post.as_deref_mut(), self.st.storage()) {
            (Some(p), Some(s)) => {
                let r = usbmenu::sram_post(s, hz, path, data, scr);
                if r.is_ok() {
                    p.len = path.len().min(p.path.len());
                    p.path[..p.len].copy_from_slice(&path.as_bytes()[..p.len]);
                    p.posted = true;
                }
                (r.map_or_else(|e| e, |()| usbmenu::SaveRes::Saved), "posted")
            }
            _ => (self.st.save_big(hz, path, data, scr), "waited"),
        };
        // 시험판 기록: 게임 중 SRAM 저장이 본체를 얼마나 세우는지
        crate::bootlog::diag_note(format_args!(
            "sram: save \"{path}\" {} bytes {how}, main core {} ms",
            data.len(),
            (hal::time::tsc() - from) / (hz / 1000).max(1)
        ));
        r.report(shell::wnote::What::Sram, path)
    }
}

/// SRAM 저장 관리 (임시 버퍼 + 서비스 scratch)
pub struct SramCtl {
    pub sram: Sram<'static>,
    scr: &'static mut [u8],
    pending: Pending,
}

impl SramCtl {
    /// 버퍼를 잡는다 (실패하면 `None` — SRAM 영속 없이 계속)
    pub fn new(t: &BspToken) -> Option<Self> {
        let img = hal::uefi::alloc_pages(t, IMG_BYTES, false)?;
        let scr = hal::uefi::alloc_pages(t, io_boot::CH, false)?;
        Some(Self {
            sram: Sram::new(img),
            scr,
            pending: Pending {
                path: [0; io_svc::PATH_MAX],
                len: 0,
                posted: false,
                which: None,
            },
        })
    }

    /// 걸어 둔 저장이 끝났으면 결과를 받는다: 실패면 알리고 다시 바뀐 것으로 둔다
    fn collect(&mut self, m: &mut Machine<'_, Msx<'_, ()>>, tsc_hz: u64) {
        let Some(code) = shell::doneroute::sram_take() else {
            return;
        };
        let Some(which) = self.pending.which.take() else {
            // SRAM 것이 아니면 같은 길로 걸어 둔 게임 DB 저장
            crate::bootlog::diag_note(format_args!("gamedb: write finished, status {code}"));
            usbmenu::SaveRes::of_status(code)
                .report(shell::wnote::What::GameDb, shell::gamedb::PATH);
            return;
        };
        let path = core::str::from_utf8(&self.pending.path[..self.pending.len]).unwrap_or("?");
        crate::bootlog::diag_note(format_args!(
            "sram: \"{path}\" write finished, status {code}"
        ));
        if !usbmenu::SaveRes::of_status(code).report(shell::wnote::What::Sram, path) {
            self.sram.write_failed(m, which, hal::time::tsc(), tsc_hz);
        }
    }

    /// 카트리지를 빼기·끝내기 앞: 걸어 둔 저장이 끝날 때까지 기다려 결과를 받는다 (최대 10 초)
    fn settle(&mut self, m: &mut Machine<'_, Msx<'_, ()>>, st: &mut dyn Vol, tsc_hz: u64) {
        let end = hal::time::tsc() + 10 * tsc_hz;
        while shell::doneroute::sram_busy() && hal::time::tsc() < end {
            // 기다리는 요청 하나를 보내면 그동안 온 저장 완료가 제 자리에 적힌다 (서비스는 건 차례로 답함)
            let _ = usbmenu::size_path(st, tsc_hz, &mut *self.scr, "SRAM");
        }
        self.collect(m, tsc_hz);
    }

    /// 아직 쓰는 중인 저장이 있는가
    pub fn busy(&self) -> bool {
        shell::doneroute::sram_busy()
    }

    /// 켤 때 불러오기 (모든 카트리지 자리 + 펌웨어 SRAM). 불러온 개수
    pub fn load(
        &mut self,
        m: &mut Machine<'_, Msx<'_, ()>>,
        src: &Src<'_>,
        st: &mut dyn Vol,
        tsc_hz: u64,
    ) -> usize {
        let mut io = VolIo {
            st,
            tsc_hz,
            scratch: &mut *self.scr,
            post: None,
        };
        self.sram.load_all(m, src, &mut io)
    }

    /// 실행 중 카트리지를 꽂은 뒤: 그 슬롯 `n` 하나만 (9.0.23 `cart_insert_file`·`special_apply` 의 `sram_load(n)` — 다른 자리·펌웨어 SRAM 은 건드리지 않음). 불러왔으면 `true`
    pub fn load_slot(
        &mut self,
        m: &mut Machine<'_, Msx<'_, ()>>,
        n: usize,
        src: &Src<'_>,
        st: &mut dyn Vol,
        tsc_hz: u64,
    ) -> bool {
        let mut io = VolIo {
            st,
            tsc_hz,
            scratch: &mut *self.scr,
            post: None,
        };
        self.sram.load_cart(m, n, src, &mut io)
    }

    /// 프레임마다: 바뀐 지 2초 지난 것을 쓴다 (넘겨받은 USB 든 펌웨어 볼륨이든 `st` 로)
    pub fn tick(
        &mut self,
        m: &mut Machine<'_, Msx<'_, ()>>,
        now: u64,
        tsc_hz: u64,
        src: &Src<'_>,
        st: &mut dyn Vol,
    ) {
        self.collect(m, tsc_hz);
        if shell::doneroute::sram_busy() {
            return; // 한 번에 하나
        }
        let mut io = VolIo {
            st,
            tsc_hz,
            scratch: &mut *self.scr,
            post: Some(&mut self.pending),
        };
        if let Some(which) = self.sram.tick(m, now, tsc_hz, src, &mut io)
            && core::mem::take(&mut self.pending.posted)
        {
            self.pending.which = Some(which);
        }
    }

    /// 이번 [`SramCtl::tick`] 에서 파일을 쓰는가
    pub fn due_now(&self, m: &mut Machine<'_, Msx<'_, ()>>, now: u64) -> bool {
        self.sram.due_now(m, now)
    }

    /// 카트리지를 빼거나 바꾸기 전에: 슬롯 `n` 의 바뀐 내용 (9.0.23 `cart_remove` 의 `sram_save(n)`). 썼으면 `true`
    pub fn save_cart(
        &mut self,
        m: &mut Machine<'_, Msx<'_, ()>>,
        n: usize,
        tsc_hz: u64,
        src: &Src<'_>,
        st: &mut dyn Vol,
    ) -> bool {
        self.settle(m, st, tsc_hz);
        let mut io = VolIo {
            st,
            tsc_hz,
            scratch: &mut *self.scr,
            post: None,
        };
        self.sram.save_cart(m, n, src, &mut io)
    }

    /// 끝낼 때: 바뀐 것 모두
    pub fn save_all(
        &mut self,
        m: &mut Machine<'_, Msx<'_, ()>>,
        tsc_hz: u64,
        src: &Src<'_>,
        st: &mut dyn Vol,
    ) -> usize {
        self.settle(m, st, tsc_hz);
        let mut io = VolIo {
            st,
            tsc_hz,
            scratch: &mut *self.scr,
            post: None,
        };
        self.sram.save_all(m, src, &mut io)
    }
}

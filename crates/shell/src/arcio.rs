// made in Kim.T.W. 수정일 : 2026-12-05
//! 묶음 파일(zip·7z·lzh·lha·pma·lzs·arj) 열기 — UEFI 쪽 (9.0.23 `fe.c` `zip_read_member`·`zin_enter`·`read_rom_file` 의 zip 길).
//! 묶음을 작업 메모리(8 MiB, 9.0.23 과 같은 한도)에 통째로 읽고, 안의 파일은 `msx_core::arcx` 로 메모리에 푼다 (USB 에 풀어 쓰지 않음).
//! 작업 자리(읽은 묶음 8 MiB + LZMA 창·BZip2 표 등 약 13.4 MB)는 처음 묶음을 열 때 한 번 잡고 계속 쓴다.

use crate::usbmenu::{self, DiskImg, Extra, Pick, Vol};
use hal::BspToken;
use msx_core::arcx::{self, Work};
use msx_core::zipx::{NameInfo, ZipError};
use shell::browse::Kind;
use shell::menu::{self, K_B, K_ENTER, K_H, K_T, Listing, Member};

/// 카세트에 녹음할 수 있는 여유 (`usbmenu` 의 보통 `.cas` 와 같음 — 녹음은 메모리에만)
const TAPE_SPARE: usize = 64 << 10;

/// 묶음 안을 보는 중 (9.0.23 `zin_enter`): 묶음 경로, 보이는 확장자, 돌아갈 자리(고른 줄·맨 윗줄)
pub struct View {
    path: [u8; io_svc::PATH_MAX],
    plen: usize,
    exts: &'static str,
    pub back: (usize, usize),
}

impl View {
    pub fn path(&self) -> &str {
        core::str::from_utf8(&self.path[..self.plen]).unwrap_or("?")
    }
}

/// 묶음에서 연 결과
#[allow(clippy::large_enum_variant)] // 돌려받아 바로 쓰고 버림 (경로 칸이 윈도우 길이라 큼)
pub enum Got {
    /// 고르기 끝 (창을 닫고 돌려줌)
    Pick(Pick),
    /// 같이 고른 것으로 적어 두고 창을 계속: 어느 메모 줄인지 (K_B 드라이브 B · K_T 카세트 · K_H 하드)
    Noted(u8),
    /// 고를 것이 둘 이상 — 목록을 묶음 안으로 바꿨음
    View(View),
}

/// 파일 고르기 창(`kind`)에서 묶음 파일 줄(`p`, `size` 바이트)에 Enter (9.0.23): 그 창 종류의 파일이 둘 이상이면 안으로 들어가고(하드 창은 늘 바로),
/// 하나면 그것을. 롬 창에 롬이 없으면 첫 파일을 롬으로. 못 열면 `None`
#[allow(clippy::too_many_arguments)]
pub fn on_file(
    t: &BspToken,
    slot: &mut ArcSlot,
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    p: &str,
    size: usize,
    kind: Kind,
    sel_top: (usize, usize),
    l: &mut Listing,
    cart_buf: &mut [u8],
    path_out: &mut [u8; io_svc::PATH_MAX],
    ex: &mut Extra,
) -> Option<Got> {
    if p.len() > io_svc::PATH_MAX {
        return None;
    }
    let a = open(t, slot, st, tsc_hz, scratch, p, size)?;
    let ap = p.as_bytes();
    let mut ni = [NameInfo::EMPTY; 64];
    let (exts, key) = match kind {
        Kind::Disk(_) => (menu::ARC_DISK, kind.arc_key()),
        Kind::Tape => (menu::ARC_TAPE, K_T),
        Kind::Hard(_) => (menu::ARC_HARD, K_H),
        _ => (menu::ARC_ROM, K_ENTER),
    };
    let n = a.names(exts, &mut ni);
    if n >= 2 && !matches!(kind, Kind::Hard(_)) {
        l.clear();
        for i in ni.iter().take(n) {
            let mut lb = [0u8; 48];
            l.add_file(menu::member_label(i.name(), &mut lb), u64::from(i.usize));
        }
        let mut v = View {
            path: [0; io_svc::PATH_MAX],
            plen: ap.len(),
            exts,
            back: sel_top,
        };
        v.path[..ap.len()].copy_from_slice(ap);
        return Some(Got::View(v));
    }
    if n >= 1 {
        return open_member(
            t,
            a,
            exts,
            0,
            ni[0].name(),
            ni[0].usize as usize,
            key,
            ap,
            cart_buf,
            path_out,
            ex,
        );
    }
    if key != K_ENTER || !matches!(kind, Kind::Rom(_) | Kind::Any) {
        return None;
    }
    let got = crate::cartio::rom_from_arc(a, 0, cart_buf)?;
    path_out[..ap.len()].copy_from_slice(ap);
    Some(Got::Pick(Pick::Cart {
        path_len: ap.len(),
        size: got,
        forced: None,
    }))
}

/// 롬 종류를 고르려고(F3) 묶음 안의 롬 하나를 `cart_buf` 에 풀어 본다. 풀린 크기. 롬이 둘 이상이거나 못 풀면 `None`
#[allow(clippy::too_many_arguments)]
pub fn peek_rom(
    t: &BspToken,
    slot: &mut ArcSlot,
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    p: &str,
    size: usize,
    cart_buf: &mut [u8],
) -> Option<usize> {
    let a = open(t, slot, st, tsc_hz, scratch, p, size)?;
    let mut ni = [NameInfo::EMPTY; 2];
    if a.names(menu::ARC_ROM, &mut ni) >= 2 {
        return None;
    }
    crate::cartio::rom_from_arc(a, 0, cart_buf)
}

/// 묶음 안 목록의 `sel` 번째 줄에 `key` (Enter·B·T·H)
#[allow(clippy::too_many_arguments)]
pub fn on_member(
    t: &BspToken,
    slot: &mut ArcSlot,
    v: &View,
    sel: usize,
    key: u8,
    l: &Listing,
    cart_buf: &mut [u8],
    path_out: &mut [u8; io_svc::PATH_MAX],
    ex: &mut Extra,
) -> Option<Got> {
    let a = current(t, slot)?;
    if sel >= l.len() {
        return None;
    }
    open_member(
        t,
        a,
        v.exts,
        sel,
        l.name(sel).as_bytes(),
        l.item(sel).size as usize,
        key,
        &v.path[..v.plen],
        cart_buf,
        path_out,
        ex,
    )
}

/// 읽어 둔 묶음의 `exts` 중 이름순 `nth` 번째(이름 `name`, 풀었을 때 `size`)를 `key` 에 맞게 메모리로 연다 (9.0.23 `insert_selected` 의 zip 길):
/// 롬 = 카트리지 버퍼, 디스크 = 1.44 MB 까지, 하드 = 12 MiB 까지(메모리 하드, 저장 안 함), 카세트 = 1 MiB 까지. 경로는 묶음 경로 `ap`
#[allow(clippy::too_many_arguments)]
fn open_member(
    t: &BspToken,
    a: &mut Arc,
    exts: &str,
    nth: usize,
    name: &[u8],
    size: usize,
    key: u8,
    ap: &[u8],
    cart_buf: &mut [u8],
    path_out: &mut [u8; io_svc::PATH_MAX],
    ex: &mut Extra,
) -> Option<Got> {
    let kind = menu::member_kind(name);
    let n = ap.len();
    let mut grab = |k: Member, spare: usize| -> Option<&'static mut [u8]> {
        if !menu::member_fits(k, size) {
            return None;
        }
        let buf = hal::uefi::alloc_pages(t, size + spare, false)?;
        (a.extract_nth(exts, nth, &mut buf[..size]).ok() == Some(size)).then_some(buf)
    };
    match (key, kind) {
        (K_B, Member::Disk) => {
            let buf = grab(Member::Disk, 0)?;
            ex.path_b[..n].copy_from_slice(ap);
            ex.disk_b = Some(DiskImg {
                path_len: n,
                size,
                buf: &mut buf[..size],
            });
            Some(Got::Noted(K_B))
        }
        (K_T | K_ENTER, Member::Tape) => {
            let buf = grab(Member::Tape, TAPE_SPARE)?;
            ex.path_t[..n].copy_from_slice(ap);
            ex.tape = Some(DiskImg {
                path_len: n,
                size,
                buf,
            });
            Some(Got::Noted(K_T))
        }
        (K_H, Member::Hard | Member::Disk) | (K_ENTER, Member::Hard) => {
            let buf = grab(Member::Hard, 0)?;
            ex.path_h[..n].copy_from_slice(ap);
            ex.hard = None;
            ex.hard_mem = Some((n, &mut buf[..size]));
            Some(if key == K_ENTER {
                Got::Pick(Pick::Hard)
            } else {
                Got::Noted(K_H)
            })
        }
        (K_ENTER, Member::Disk) => {
            let buf = grab(Member::Disk, 0)?;
            path_out[..n].copy_from_slice(ap);
            Some(Got::Pick(Pick::Disk {
                path_len: n,
                size,
                buf: &mut buf[..size],
            }))
        }
        (K_ENTER, Member::Rom | Member::Other) => {
            let got = a.extract_nth(exts, nth, cart_buf).ok().filter(|&s| s > 0)?;
            path_out[..n].copy_from_slice(ap);
            Some(Got::Pick(Pick::Cart {
                path_len: n,
                size: got,
                forced: None,
            }))
        }
        _ => None,
    }
}

/// 읽어 둔 묶음과 풀기 작업 자리
pub struct Arc {
    buf: &'static mut [u8],
    len: usize,
    w: Work<'static>,
}

/// 작업 자리를 담는 칸 (메인 고리의 `usbmenu::Persist` 가 가짐 — 예전엔 메인 코어 전용 정적 칸 `ARC` 였음)
pub struct ArcSlot(Option<Arc>);

impl ArcSlot {
    pub const fn new() -> Self {
        Self(None)
    }

    /// 작업 자리 (처음이면 잡음, 못 잡으면 `None`)
    fn get(&mut self, t: &BspToken) -> Option<&mut Arc> {
        if self.0.is_none() {
            let buf = hal::uefi::alloc_pages(t, menu::ARC_FILE_MAX, false)?;
            let bytes = hal::uefi::alloc_pages(t, Work::BYTES, false)?;
            let words = hal::uefi::alloc_u32(t, Work::WORDS, false)?;
            self.0 = Some(Arc {
                buf,
                len: 0,
                w: Work::new(bytes, words)?,
            });
        }
        self.0.as_mut()
    }
}

impl Default for ArcSlot {
    fn default() -> Self {
        Self::new()
    }
}

/// 묶음 파일 `path`(`size` 바이트)을 작업 메모리에 읽는다. 8 MiB 를 넘거나 못 읽으면 `None`
pub fn open<'a>(
    t: &BspToken,
    slot: &'a mut ArcSlot,
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    path: &str,
    size: usize,
) -> Option<&'a mut Arc> {
    if size == 0 || size > menu::ARC_FILE_MAX {
        return None;
    }
    let a = slot.get(t)?;
    a.len = 0;
    if !usbmenu::read_file(st, tsc_hz, path, size, scratch, &mut a.buf[..size]) {
        return None;
    }
    a.len = size;
    Some(a)
}

/// 지금 읽어 둔 묶음 (앞서 [`open`] 한 것)
pub fn current<'a>(t: &BspToken, slot: &'a mut ArcSlot) -> Option<&'a mut Arc> {
    slot.get(t).filter(|a| a.len > 0)
}

impl Arc {
    /// `exts` 가 맞는 파일들의 이름·크기 (이름순, 64 개까지). 깨졌으면 0
    pub fn names(&mut self, exts: &str, out: &mut [NameInfo]) -> usize {
        arcx::names(&self.buf[..self.len], exts, out, &mut self.w).unwrap_or(0)
    }

    /// `exts` 가 맞는 것 중 이름순 `nth` 번째를 `out` 앞에 푼다. 풀린 크기
    pub fn extract_nth(
        &mut self,
        exts: &str,
        nth: usize,
        out: &mut [u8],
    ) -> Result<usize, ZipError> {
        let mut name = [0u8; 64];
        arcx::extract_nth(
            &self.buf[..self.len],
            exts,
            nth as i32,
            out,
            &mut name,
            &mut self.w,
        )
        .map(|r| r.0)
    }

    /// 확장자가 맞는 첫 파일 (`exts` 가 비면 아무 파일). 풀린 크기
    pub fn extract(&mut self, exts: &str, out: &mut [u8]) -> Result<usize, ZipError> {
        let mut name = [0u8; 64];
        arcx::extract(&self.buf[..self.len], exts, out, &mut name, &mut self.w).map(|r| r.0)
    }
}

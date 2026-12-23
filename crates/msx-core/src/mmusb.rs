// made in Kim.T.W. 수정일 : 2026-12-23
//! X86 Multimedia 의 USB 직접 접근 (9.0.23 `src/mmusb.c`·`mmusb.h`, 읽기 전용): 영상 포트 24h~27h 의 명령 20h~29h.
//! USB 를 MSX-DOS 드라이브로 붙이지 않고, MSX 쪽 재생기(X86MP3·X86MV)가 카트리지에게 "USB 목록 → 폴더 목록 → 파일 열기·읽기"를 시킨다.
//! 명령은 24h 에 쓰고, 인자는 26h 로 차례로(작은 바이트부터), 결과는 25h 에서 차례로 읽는다 ([`crate::mmvid`] 가 포트를 맡고 이 모듈을 부른다).
//!
//!   20 CHANGE   인자 없음. 결과: 바뀜 번호(1바이트, USB 가 꽂히거나 빠질 때 +1), USB 수(1바이트)
//!   21 VOLS     인자: 시작 번호(1). 결과: 종류(0 있음, FFh 끝), 번호, 플래그(bit0 시스템 USB), 이름 길이, 이름(UTF-8)
//!   22 SEL      인자: USB 번호(1). 그 USB 의 맨 위 폴더로. 열려 있던 파일은 닫힘. 없는 번호면 오류
//!   23 CD       인자: 항목 번호(2). FFFFh = 위 폴더. 마지막 24 LIST 의 번호. 폴더가 아니거나 맨 위에서 위로면 오류
//!   24 LIST     인자: 시작(2), 개수(1, 1~8), 걸러내기(1: 0 모든 파일, 아니면 bit0 mp3·wav·flac, bit1 mv2, bit2 나머지, bit3 영상, bit4 MV5~MVC. 폴더는 항상).
//!               결과: 전체 항목 수(2), 이번 개수(1), 플래그(bit0 = 항목이 너무 많아 앞 4096개만), 항목마다 [종류(0 파일,1 폴더), 크기(4), 이름 길이(1), 이름]. 폴더 먼저, 이름순(대소문자 무시)
//!   25 OPEN     인자: 항목 번호(2). 파일을 열고 결과: 크기(4). 한 번에 하나
//!   26 READ     인자: 바이트 수(2, 최대 1024). 결과: 읽은 바이트들. 파일 끝에 닿으면 끝(bit2)
//!   27 SEEK     인자: 위치(4). 파일 크기로 잘림
//!   28 CLOSE    인자 없음
//!   29 INFO     인자 없음. 결과: USB 번호(1, 없으면 FFh), 파일 열림(1), 크기(4), 위치(4), 경로(UTF-8, 00h 로 끝)
//!
//! 실제 USB 는 [`UsbHost`] 특성으로 받는다(9.0.23 `UsbHost{vols, list, read_at}`): 호출마다 `&mut dyn UsbHost` 로 넘긴다(할당 없음). 긴 이름은 우리 쪽 상자 크기([`NAME_LEN`] − 1)를 넘으면 호스트가 뺀다.
//! 큰 상자(항목 4096 개 ≈ 1.1 MB)는 호출하는 쪽이 0 으로 채운 메모리에 놓는다(모든 필드가 0 으로 유효) — 놓은 뒤 [`MmUsb::reset`] 을 한 번 부를 것.

/// 상태 비트 (9.0.23 `MMU_*`)
pub const MMU_END: u8 = 4;
pub const MMU_ERR: u8 = 8;
pub const MMU_LEND: u8 = 16;
/// 한 폴더에서 다루는 항목 수 최대
pub const MAXE: usize = 4096;

/// USB 를 기다리는 길 이름표 (시험판 `usb-route` 에서만 값을 남김 — 어느 길이 얼마나 기다리는지 로그에 길별로 세려고)
pub const ROUTE_LIST: u8 = 1;
pub const ROUTE_READ: u8 = 2;
pub const ROUTE_VID_DRAW: u8 = 3;
pub const ROUTE_VID_FEED: u8 = 4;
pub const ROUTE_MP3_OPEN: u8 = 5;
pub const ROUTE_IMG_READ: u8 = 6;
pub const ROUTE_FIND: u8 = 7;
pub const ROUTE_THUMB: u8 = 8;
/// 가상 하드 읽기 (진단판 측정): 받아 둔 덩어리에서 바로 답한 횟수 / MSX 가 기다린 횟수와 시간
pub const ROUTE_HD_HIT: u8 = 9;
pub const ROUTE_HD_STALL: u8 = 10;
/// 이름표 개수 (0 = 이름 없는 길 포함)
pub const ROUTE_COUNT: usize = 11;

#[cfg(feature = "usb-route")]
static ROUTE_NOW: core::sync::atomic::AtomicU8 = core::sync::atomic::AtomicU8::new(0);

/// 지금부터 USB 를 부르는 길 이름표를 붙인다 (0 = 떼기). 제품판에서는 아무것도 안 함
#[inline(always)]
pub fn usb_route(_r: u8) {
    #[cfg(feature = "usb-route")]
    ROUTE_NOW.store(_r, core::sync::atomic::Ordering::Relaxed);
}

/// 지금 붙은 길 이름표 (시험판 전용)
#[cfg(feature = "usb-route")]
pub fn usb_route_now() -> u8 {
    ROUTE_NOW.load(core::sync::atomic::Ordering::Relaxed)
}
/// 이름 상자 크기(끝 NUL 포함) — 9.0.23 은 384 였으나 우리는 255 바이트 + NUL 로 줄여 4096 개가 약 1.1 MB
pub const NAME_LEN: usize = 256;
const RES_MAX: usize = 1100;
const MAXV: usize = 32;
const NAME_MAX_OUT: usize = 100;
const PATH: usize = 1024;
const FPATH: usize = 1100;

/// 폴더 항목 (이름은 UTF-8, NUL 로 끝)
#[derive(Clone, Copy)]
pub struct UsbEnt {
    pub name: [u8; NAME_LEN],
    pub is_dir: bool,
    pub size: u32,
}

impl UsbEnt {
    pub const fn zero() -> Self {
        Self { name: [0; NAME_LEN], is_dir: false, size: 0 }
    }
    /// 이름을 채운다 (너무 길면 `false` — 호스트는 그런 항목을 빼야 함)
    pub fn set(&mut self, name: &str, is_dir: bool, size: u32) -> bool {
        if name.len() >= NAME_LEN {
            return false;
        }
        self.name = [0; NAME_LEN];
        self.name[..name.len()].copy_from_slice(name.as_bytes());
        self.is_dir = is_dir;
        self.size = size;
        true
    }
}

/// USB 드라이브 하나 (이름 = 사람이 읽는 이름, 키 = 경로 맨 앞 `0:` 같은 것)
#[derive(Clone, Copy)]
pub struct UsbVol {
    pub name: [u8; 64],
    pub key: [u8; 8],
    pub boot: bool,
}

impl UsbVol {
    pub const fn zero() -> Self {
        Self { name: [0; 64], key: [0; 8], boot: false }
    }
    pub fn set(&mut self, name: &str, key: &str, boot: bool) {
        self.name = [0; 64];
        self.key = [0; 8];
        let n = name.len().min(63);
        self.name[..n].copy_from_slice(&name.as_bytes()[..n]);
        let k = key.len().min(7);
        self.key[..k].copy_from_slice(&key.as_bytes()[..k]);
        self.boot = boot;
    }
}

/// 실제 USB (9.0.23 `UsbHost`). 경로는 UTF-8 바이트(끝 NUL 없음), 구분 글자는 [`UsbHost::sep`].
pub trait UsbHost {
    /// 드라이브 목록을 `out` 에 채우고 수를 돌려준다 (실패 = 음수)
    fn vols(&mut self, out: &mut [UsbVol]) -> i32;
    /// 폴더 항목(`.`·`..` 포함해도 됨 — 이 모듈이 거름)을 `out` 에 채우고 수를 돌려준다 (실패 = 음수)
    fn list(&mut self, dir: &[u8], out: &mut [UsbEnt]) -> i32;
    /// `path` 의 `off` 부터 `buf.len()` 바이트를 읽는다. 성공하면 `true`
    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool;
    /// 기다리지 않는 [`UsbHost::read_at`]: 읽어 둔 것이 있으면 `Some(성공)`, 아직이면 요청만 걸고 `None` (같은 읽기를 나중에 다시 부름).
    /// 기본은 기다리는 `read_at` 그대로 — 가상 하드 볼륨([`crate::vhdvol`])이 써서 MSX 실행 중 본 코어가 USB 를 기다리지 않게 한다
    fn read_at_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        Some(self.read_at(path, off, buf))
    }
    /// 소리 흐름(USB MP3·WAV·FLAC 직접 재생)이 쓰는 기다리지 않는 읽기 — [`UsbHost::read_at_nb`] 와 같은데 받아 두는 칸이 따로라 가상 하드 읽기와 서로 밀어내지 않는다.
    /// 읽기는 [`UsbHost::nb_chunk`] 경계를 넘지 않아야 바로 답을 받는다. 기본은 기다리는 `read_at`
    fn read_stream_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        Some(self.read_at(path, off, buf))
    }
    /// 영상 재생(X86MV)이 쓰는 기다리지 않는 읽기 — [`UsbHost::read_stream_nb`] 와 같은데 받아 두는 칸이 따로다 (`which` 0 = 화면 읽기, 1 = 소리 조각 읽기, 2 = MP4 소리 읽기 — 화면과 같은 창이되 줄이 달라 서로 안 밀어냄. 서로·소리 흐름·가상 하드와 덩어리를 밀어내지 않음).
    /// 읽기는 [`UsbHost::nb_chunk`] 경계를 넘지 않아야 바로 답을 받는다. 기본은 [`UsbHost::read_stream_nb`] (= 기다리는 `read_at`)
    fn read_vid_nb(&mut self, _which: u8, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        self.read_stream_nb(path, off, buf)
    }
    /// 기다리지 않는 읽기가 한 번에 받아 두는 덩어리 크기 (0 = 기다리지 않는 읽기 없음 — 모두 기다리는 읽기)
    fn nb_chunk(&self) -> u32 {
        0
    }
    /// 폴더 `dir` 의 항목을 원래 순서에서 `skip` 개(**서비스가 센 항목 수**) 건너뛰고 `out` 이 찰 때까지(또는 끝까지) 채운다. 돌려주는 것 = (채운 수, 소비한 항목 수).
    /// 이름이 상자보다 길어 뺀 항목은 소비에는 들고 채움에는 안 든다. 실패·지원 안 함 = `None`. 큰 폴더를 통째로 올리지 않고 DOS 경로를 찾는 데([`crate::mmfind`]) 쓴다
    fn list_range(&mut self, _dir: &[u8], _skip: u32, _out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        None
    }
    /// 경로 구분 글자 (기본 역슬래시)
    fn sep(&self) -> u8 {
        b'\\'
    }
    /// 시계(ms). 없으면 `None` — 목록 캐시가 시간으로 만료되지 않음 (있으면 20 초)
    fn now_ms(&mut self) -> Option<u32> {
        None
    }
    /// USB 에 쓸 수 있는가 — 가상 하드(`vhdvol`)가 MSX 가 쓴 것을 되쓸지 정함. 기본: 아니오(읽기 전용)
    fn can_write(&self) -> bool {
        false
    }
    /// 파일을 만들거나 통째로 덮어씀 (가상 하드 되쓰기용). 경로 구분은 [`UsbHost::sep`]. 기본: 못 함
    fn write_file(&mut self, _path: &[u8], _data: &[u8]) -> bool {
        false
    }
    /// 폴더를 만듦 (가상 하드 되쓰기용). 기본: 못 함
    fn make_dir(&mut self, _path: &[u8]) -> bool {
        false
    }
    /// 기다리지 않는 [`UsbHost::write_file`]: 끝났으면 `Some(성공)`, 맡기고 아직이면 `None` — 같은 경로·같은 내용으로 다시 부르면 결과를 준다.
    /// 가상 하드의 되쓰기가 본 코어를 멈추지 않게 쓴다. 기본은 기다리는 `write_file`
    fn write_file_nb(&mut self, path: &[u8], data: &[u8]) -> Option<bool> {
        Some(self.write_file(path, data))
    }
    /// 기다리지 않는 폴더 만들기 (결과는 안 봄 — 요청은 들어온 차례로 처리되므로 뒤의 파일 쓰기보다 먼저 된다). 기본은 `make_dir`
    fn make_dir_nb(&mut self, path: &[u8]) -> bool {
        self.make_dir(path)
    }
    /// 기다리지 않는 파일 지우기 (결과는 안 봄). 기본은 `delete_file`
    fn delete_file_nb(&mut self, path: &[u8]) -> bool {
        self.delete_file(path)
    }
    /// 파일을 지움 (가상 하드 되쓰기용). 기본: 못 함
    fn delete_file(&mut self, _path: &[u8]) -> bool {
        false
    }
    /// 마지막으로 실패한 쓰기(`write_file`·`make_dir`·`delete_file`)의 이유 (`WERR_*`). 성공하면 0 으로 돌아간다. 위쪽이 화면에 "왜 못 썼는지" 알리는 데 쓴다
    fn write_error(&self) -> u8 {
        WERR_NONE
    }
    /// X86 Multimedia 가 MSX 디스크의 파일을 드라이브 글자(`drive`, A: = 0)와 DOS 경로로 여는 길이 있는가 (9.0.23 `mmvid_set_disk` — IDENT 능력 bit5). 기본: 없음
    fn has_disk(&self) -> bool {
        false
    }
    /// MSX 디스크의 파일을 찾는다 (9.0.23 `MmDisk.find` = `vhd_dfind`): 호스트 파일이면 `out` 에 경로(0 끝)를 쓴다. 기본: 가상 하드가 아님
    fn disk_find(&mut self, _drive: usize, _path: &[u8], _out: &mut [u8]) -> DiskFind {
        DiskFind::NotVhd
    }
    /// MSX DOS 드라이브(`drive`, A: = 0) 안 `path` 의 긴 이름(UTF-8)을 `out` 에 (소리 쪽 07h → 08h·0Dh). `None` = DOS 드라이브가 아님, `Some(0)` = 긴 이름 없음. 기본: DOS 드라이브를 모름
    fn disk_lfn(&mut self, _drive: usize, _path: &[u8], _out: &mut [u8]) -> Option<usize> {
        None
    }
}

/// [`UsbHost::disk_find`] 의 결과 (9.0.23 은 1·0·-1)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiskFind {
    /// 호스트 파일: `out` 에 경로가 있음 (경로 길이, 파일 크기)
    Host(usize, u32),
    /// 그 드라이브에는 있으나 그런 파일이 없음 (오류 8)
    Missing,
    /// 읽을 수 없는 드라이브 — 가상 하드 폴더가 아님·디스크 없음·없는 글자 (오류 9)
    NotVhd,
}

/// [`UsbHost::write_error`] 의 이유 번호
pub const WERR_NONE: u8 = 0;
/// 자리가 모자람
pub const WERR_FULL: u8 = 1;
/// 쓰기 보호(볼륨·장치)
pub const WERR_RO: u8 = 2;
/// 이 파일 시스템에는 쓸 수 없음(FAT12 쓰기, 펌웨어가 못 쓰는 exFAT 등)
pub const WERR_UNSUPPORTED: u8 = 3;
/// 경로가 너무 길거나 쓸 수 없는 이름
pub const WERR_PATH: u8 = 4;
/// 쓴 뒤 다시 읽어 보니 다름
pub const WERR_VERIFY: u8 = 5;
/// 그 밖의 장치·펌웨어 오류, 시간 초과
pub const WERR_IO: u8 = 6;

impl core::fmt::Debug for dyn UsbHost + '_ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("dyn UsbHost")
    }
}

/// 호스트가 없을 때 쓰는 자리: 모든 것이 실패 (`MmUsb::available` 이 거짓)
pub struct NoUsb;

impl UsbHost for NoUsb {
    fn vols(&mut self, _out: &mut [UsbVol]) -> i32 {
        -1
    }
    fn list(&mut self, _dir: &[u8], _out: &mut [UsbEnt]) -> i32 {
        -1
    }
    fn read_at(&mut self, _path: &[u8], _off: u32, _buf: &mut [u8]) -> bool {
        false
    }
}

/// 소리 쪽(`mvsnd`)의 USB MP3 직접 재생이 쓰는 파일 길: `mmusb` 에서 열어 둔 파일 + 실제 USB (9.0.23 `mvsnd_set_usbfile` + `MvFileOps.read_at`)
pub struct UsbFile<'b, H: UsbHost + ?Sized> {
    pub mmu: &'b MmUsb,
    pub host: &'b mut H,
}

impl<H: UsbHost + ?Sized> crate::mvsnd::MvFile for UsbFile<'_, H> {
    fn cur(&mut self, out: &mut [u8]) -> Option<(usize, u32)> {
        let (p, sz) = self.mmu.cur_file()?;
        let n = p.len().min(out.len());
        out[..n].copy_from_slice(&p[..n]);
        Some((n, sz))
    }
    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
        self.host.read_at(path, off, buf)
    }
    fn read_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        self.host.read_stream_nb(path, off, buf)
    }
    fn nb_chunk(&self) -> u32 {
        self.host.nb_chunk()
    }
    fn now_ms(&mut self) -> Option<u32> {
        self.host.now_ms()
    }
    fn find(&mut self, dos: &[u8], out: &mut [u8]) -> Option<(usize, u32)> {
        let (n, f) = crate::mmfind::resolve(self.host, dos, out)?;
        (!f.is_dir).then_some((n, f.size))
    }
    /// 긴 이름의 찾는 곳: 드라이브 글자가 붙은 경로이고 그 글자가 MSX DOS 드라이브면 **거기서만** 찾는다 — 못 찾거나 아직 읽지 못해도 USB 루트를 다시 보지 않고 길이 0.
    /// 글자가 없거나 DOS 드라이브가 아니면 USB 루트 ([`crate::mmfind::resolve`])
    fn lfn(&mut self, dos: &[u8], out: &mut [u8]) -> Option<usize> {
        // 드라이브 글자가 MSX DOS 드라이브면 거기서만 (USB 에서 같은 이름을 잘못 집지 않게)
        if let [d, b':', ..] = dos
            && d.is_ascii_alphabetic()
            && let Some(n) = self.host.disk_lfn(usize::from(d.to_ascii_uppercase() - b'A'), dos, out)
        {
            return (n > 0).then_some(n);
        }
        let mut p = [0u8; 1024];
        let (_, f) = crate::mmfind::resolve(self.host, dos, &mut p)?;
        if f.nlen == 0 || f.nlen > out.len() {
            return None;
        }
        out[..f.nlen].copy_from_slice(&f.name[..f.nlen]);
        Some(f.nlen)
    }
}

fn slen(s: &[u8]) -> usize {
    s.iter().position(|&c| c == 0).unwrap_or(s.len())
}

/// NUL 로 끝나는 `src` 를 `dst`(끝 NUL 포함 `dst.len()` 이하)에 복사
fn scopy(dst: &mut [u8], src: &[u8]) {
    let n = slen(src).min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&src[..n]);
    if n < dst.len() {
        dst[n] = 0;
    }
}

fn ucase(c: u8) -> u8 {
    if c.is_ascii_lowercase() { c - 32 } else { c }
}

/// 대소문자를 가리지 않는 비교 (9.0.23 `ncmp`: 앞이 같다가 달라진 글자의 차)
fn ncmp(a: &[u8], b: &[u8]) -> i32 {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && a[i] != 0 && ucase(a[i]) == ucase(*b.get(j).unwrap_or(&0)) {
        i += 1;
        j += 1;
    }
    i32::from(ucase(*a.get(i).unwrap_or(&0))) - i32::from(ucase(*b.get(j).unwrap_or(&0)))
}

fn ext_is(n: &[u8], e: &str) -> bool {
    let (l, k) = (slen(n), e.len());
    if l <= k + 1 || n[l - k - 1] != b'.' {
        return false;
    }
    e.bytes().enumerate().all(|(i, c)| ucase(n[l - k + i]) == ucase(c))
}

fn pass_filter(e: &UsbEnt, f: u8) -> bool {
    if e.is_dir || f == 0 {
        return true;
    }
    let n = &e.name[..];
    let audio = ext_is(n, "mp3") || ext_is(n, "wav") || ext_is(n, "flac");
    let mv2 = ext_is(n, "mv2");
    let mp4 = ext_is(n, "mp4") || ext_is(n, "m4v") || ext_is(n, "mov") || ext_is(n, "avi") || ext_is(n, "mkv");
    let mvx = ext_is(n, "mv5") || ext_is(n, "mv8") || ext_is(n, "mvc");
    ((f & 1 != 0) && audio)
        || ((f & 2 != 0) && mv2)
        || ((f & 8 != 0) && (mv2 || mp4))
        || ((f & 16 != 0) && mvx)
        || ((f & 4 != 0) && !audio && !mv2 && !((f & 8 != 0) && mp4) && !((f & 16 != 0) && mvx))
}

/// 큰 상태. 0 으로 채워도 유효 (`reset` 을 부르면 전원 투입 상태)
pub struct MmUsb {
    ents: [UsbEnt; MAXE],
    ord: [u16; MAXE],
    vol: [UsbVol; MAXV],
    nv: usize,
    gen_no: u8,
    sig: u32,
    /// 고른 USB 번호 (-1 = 없음)
    sel: i32,
    path: [u8; PATH],
    nent: usize,
    trunc: bool,
    lpath: [u8; PATH],
    lfilter: u8,
    lvalid: bool,
    rpath: [u8; PATH],
    rn: usize,
    rvalid: bool,
    rms: u32,
    fopen: bool,
    fpath: [u8; FPATH],
    fsize: u32,
    fpos: u32,
    res: [u8; RES_MAX],
    res_n: usize,
    res_pos: usize,
}

impl MmUsb {
    pub const fn new() -> Self {
        Self {
            ents: [UsbEnt::zero(); MAXE],
            ord: [0; MAXE],
            vol: [UsbVol::zero(); MAXV],
            nv: 0,
            gen_no: 0,
            sig: 0,
            sel: 0,
            path: [0; PATH],
            nent: 0,
            trunc: false,
            lpath: [0; PATH],
            lfilter: 0,
            lvalid: false,
            rpath: [0; PATH],
            rn: 0,
            rvalid: false,
            rms: 0,
            fopen: false,
            fpath: [0; FPATH],
            fsize: 0,
            fpos: 0,
            res: [0; RES_MAX],
            res_n: 0,
            res_pos: 0,
        }
    }

    /// 꽂을 때·리셋: 열린 파일·선택 해제 (9.0.23 `mmusb_reset` — 목록 상자 `ents` 는 그대로)
    pub fn reset(&mut self) {
        self.nv = 0;
        self.gen_no = 0;
        self.sig = 0;
        self.sel = -1;
        self.path[0] = 0;
        self.nent = 0;
        self.trunc = false;
        self.lpath[0] = 0;
        self.lfilter = 0;
        self.lvalid = false;
        self.rpath[0] = 0;
        self.rn = 0;
        self.rvalid = false;
        self.rms = 0;
        self.fopen = false;
        self.fpath[0] = 0;
        self.fsize = 0;
        self.fpos = 0;
        self.res_n = 0;
        self.res_pos = 0;
    }

    /// 결과 바이트를 차례로 (9.0.23 `mmusb_get`)
    pub fn get(&mut self) -> u8 {
        if self.res_pos < self.res_n {
            self.res_pos += 1;
            self.res[self.res_pos - 1]
        } else {
            0
        }
    }

    /// 명령 `cmd` 의 인자 수, USB 명령이 아니면 `None` (9.0.23 `mmusb_args`)
    pub fn args(cmd: u8) -> Option<usize> {
        match cmd {
            0x20 | 0x28 | 0x29 => Some(0),
            0x21 | 0x22 => Some(1),
            0x23 | 0x25 | 0x26 => Some(2),
            0x24 | 0x27 => Some(4),
            _ => None,
        }
    }

    /// USB 가 꽂히거나 빠질 때마다 +1 되는 바뀜 번호 (CHANGE 20h 가 주는 값) — 썸네일 캐시가 USB 바뀜을 알아채는 데 씀
    pub fn gen_no(&self) -> u8 {
        self.gen_no
    }

    /// OPEN 해 둔 파일의 경로(UTF-8)·크기 (있으면) — 소리 쪽(0Ch USB MP3)이 읽는다
    pub fn cur_file(&self) -> Option<(&[u8], u32)> {
        self.fopen.then(|| (&self.fpath[..slen(&self.fpath)], self.fsize))
    }

    /// 마지막 LIST 의 `idx` 번째 **파일**의 경로·크기 (영상 OPEN 용)
    pub fn entry_file(&self, idx: usize, sep: u8, out: &mut [u8]) -> Option<u32> {
        let e = if self.sel >= 0 { self.entry(idx)? } else { return None };
        if e.is_dir {
            return None;
        }
        let mut np = [0u8; FPATH];
        child_path(&self.path, &mut np, sep, e)?;
        scopy(out, &np);
        Some(e.size)
    }

    fn res_clear(&mut self) {
        self.res_n = 0;
        self.res_pos = 0;
    }

    fn res_put(&mut self, b: u8) {
        if self.res_n < RES_MAX {
            self.res[self.res_n] = b;
            self.res_n += 1;
        }
    }

    fn res_u16(&mut self, v: u32) {
        self.res_put(v as u8);
        self.res_put((v >> 8) as u8);
    }

    fn res_u32(&mut self, v: u32) {
        self.res_u16(v & 0xFFFF);
        self.res_u16(v >> 16);
    }

    fn close_file(&mut self) {
        self.fopen = false;
        self.fsize = 0;
        self.fpos = 0;
    }

    fn deselect(&mut self) {
        self.rvalid = false;
        self.sel = -1;
        self.path[0] = 0;
        self.lvalid = false;
        self.nent = 0;
        self.close_file();
    }

    /// USB 목록을 새로 읽고, 달라졌으면 바뀜 번호 +1. 고른 USB 가 사라지거나 바뀌었으면 선택 해제
    fn refresh_vols<H: UsbHost + ?Sized>(&mut self, host: &mut H) {
        let (mut selkey, mut selname) = ([0u8; 8], [0u8; 64]);
        if self.sel >= 0 && (self.sel as usize) < self.nv {
            scopy(&mut selkey, &self.vol[self.sel as usize].key);
            scopy(&mut selname, &self.vol[self.sel as usize].name);
        }
        let n = host.vols(&mut self.vol);
        let n = if n < 0 { 0 } else { (n as usize).min(MAXV) };
        let mut h: u32 = 2_166_136_261;
        for v in &self.vol[..n] {
            for &c in v.key.iter().take(slen(&v.key)).chain(v.name.iter().take(slen(&v.name))) {
                h = (h ^ u32::from(c)).wrapping_mul(16_777_619);
            }
            h = (h ^ 0xFF).wrapping_mul(16_777_619);
        }
        self.nv = n;
        if h != self.sig {
            self.sig = h;
            self.gen_no = self.gen_no.wrapping_add(1);
        }
        if self.sel >= 0 {
            let s = self.sel as usize;
            let same = s < n && slen(&self.vol[s].key) == slen(&selkey) && self.vol[s].key[..slen(&selkey)] == selkey[..slen(&selkey)] && slen(&self.vol[s].name) == slen(&selname) && self.vol[s].name[..slen(&selname)] == selname[..slen(&selname)];
            if !same {
                self.deselect();
            }
        }
    }

    fn ord_gt(&self, a: u16, b: u16) -> bool {
        let (x, y) = (&self.ents[usize::from(a)], &self.ents[usize::from(b)]);
        if x.is_dir != y.is_dir {
            return !x.is_dir && y.is_dir;
        }
        ncmp(&x.name, &y.name) > 0
    }

    /// 지금 폴더를 읽어 걸러 정렬한다. 이미 그 폴더·그 거름이면 그대로. 실패하면 `false`
    fn load_list<H: UsbHost + ?Sized>(&mut self, host: &mut H, filter: u8) -> bool {
        if self.lvalid && self.lfilter == filter && self.lpath[..slen(&self.lpath)] == self.path[..slen(&self.path)] {
            return true;
        }
        self.lvalid = false;
        self.nent = 0;
        self.trunc = false;
        if self.sel < 0 {
            return false;
        }
        let now = host.now_ms();
        let n;
        let fresh = self.rvalid && self.rpath[..slen(&self.rpath)] == self.path[..slen(&self.path)] && now.is_none_or(|t| t.wrapping_sub(self.rms) < 20_000);
        if fresh {
            n = self.rn; // 필터만 바뀐 경우 USB 를 다시 읽지 않음
        } else {
            self.rvalid = false;
            let dir = self.path;
            usb_route(ROUTE_LIST);
            let r = host.list(&dir[..slen(&dir)], &mut self.ents);
            usb_route(0);
            if r < 0 {
                return false;
            }
            n = (r as usize).min(MAXE);
            self.rn = n;
            scopy(&mut self.rpath, &self.path);
            self.rms = now.unwrap_or(0);
            self.rvalid = true;
        }
        if n >= MAXE {
            self.trunc = true;
        }
        let mut k = 0usize;
        for i in 0..n {
            let e = &self.ents[i];
            let nm = &e.name[..slen(&e.name)];
            if nm.is_empty() || nm == b"." || nm == b".." {
                continue;
            }
            if ncmp(&e.name, b"X86MSX.VHD\0") == 0 {
                continue; // 가상 하드 설정 파일은 MSX 쪽 어디서도 안 보임
            }
            if !pass_filter(e, filter) {
                continue;
            }
            self.ord[k] = i as u16;
            k += 1;
        }
        // 셸 정렬 (9.0.23 그대로 — 같은 이름의 순서까지 같게)
        let mut gap = k / 2;
        while gap > 0 {
            for i in gap..k {
                let t = self.ord[i];
                let mut j = i;
                while j >= gap && self.ord_gt(self.ord[j - gap], t) {
                    self.ord[j] = self.ord[j - gap];
                    j -= gap;
                }
                self.ord[j] = t;
            }
            gap /= 2;
        }
        self.nent = k;
        self.lfilter = filter;
        scopy(&mut self.lpath, &self.path);
        self.lvalid = true;
        true
    }

    fn entry(&self, idx: usize) -> Option<&UsbEnt> {
        (self.lvalid && idx < self.nent).then(|| &self.ents[usize::from(self.ord[idx])])
    }

    /// 명령 하나를 실행한다. 돌려주는 값 = 상태 비트 (`MMU_*`). `arg` 는 인자 바이트들(`args(cmd)` 개 이상)
    pub fn run<H: UsbHost + ?Sized>(&mut self, host: &mut H, available: bool, cmd: u8, arg: &[u8]) -> u8 {
        self.res_clear();
        if !available {
            return MMU_ERR;
        }
        let a = |i: usize| -> u32 { u32::from(*arg.get(i).unwrap_or(&0)) };
        let sep = host.sep();
        let mut st = 0u8;
        match cmd {
            0x20 => {
                self.refresh_vols(host);
                let (g, n) = (self.gen_no, self.nv as u8);
                self.res_put(g);
                self.res_put(n);
            }
            0x21 => {
                let i = a(0) as usize;
                if i == 0 {
                    self.refresh_vols(host);
                }
                if i >= self.nv {
                    self.res_put(0xFF);
                    st |= MMU_LEND;
                } else {
                    self.res_put(0);
                    self.res_put(i as u8);
                    let boot = u8::from(self.vol[i].boot);
                    self.res_put(boot);
                    let l = slen(&self.vol[i].name);
                    self.res_put(l as u8);
                    for k in 0..l {
                        let c = self.vol[i].name[k];
                        self.res_put(c);
                    }
                }
            }
            0x22 => {
                self.refresh_vols(host);
                if a(0) as usize >= self.nv {
                    st |= MMU_ERR;
                } else {
                    self.close_file();
                    self.sel = a(0) as i32;
                    let key = self.vol[self.sel as usize].key;
                    scopy(&mut self.path, &key);
                    self.lvalid = false;
                    self.rvalid = false;
                    self.nent = 0;
                }
            }
            0x23 => {
                let idx = (a(0) | (a(1) << 8)) as usize;
                if self.sel < 0 {
                    st |= MMU_ERR;
                } else if idx == 0xFFFF {
                    let n = slen(&self.path);
                    let mut k = n;
                    while k > 0 && self.path[k - 1] != sep {
                        k -= 1;
                    }
                    if k == 0 {
                        st |= MMU_ERR; // 맨 위
                    } else {
                        self.path[k - 1] = 0;
                        self.lvalid = false;
                        self.rvalid = false;
                        self.close_file();
                    }
                } else {
                    let mut np = [0u8; PATH];
                    let ok = match self.entry(idx) {
                        Some(e) if e.is_dir => child_path(&self.path, &mut np, sep, e).is_some(),
                        _ => false,
                    };
                    if !ok {
                        st |= MMU_ERR;
                    } else {
                        scopy(&mut self.path, &np);
                        self.lvalid = false;
                        self.rvalid = false;
                        self.nent = 0;
                        self.close_file();
                    }
                }
            }
            0x24 => {
                let start = a(0) | (a(1) << 8);
                let mut cnt = a(2) as usize;
                let f = a(3) as u8;
                if self.sel < 0 || !self.load_list(host, f) {
                    st |= MMU_ERR;
                } else {
                    cnt = cnt.clamp(1, 8);
                    self.res_u16(self.nent as u32);
                    if start as usize >= self.nent {
                        self.res_put(0);
                        let t = u8::from(self.trunc);
                        self.res_put(t);
                        st |= MMU_LEND;
                    } else {
                        let m = (self.nent - start as usize).min(cnt);
                        self.res_put(m as u8);
                        let t = u8::from(self.trunc);
                        self.res_put(t);
                        for i in 0..m {
                            let e = self.ents[usize::from(self.ord[start as usize + i])];
                            let mut l = slen(&e.name);
                            if l > NAME_MAX_OUT {
                                l = NAME_MAX_OUT;
                                while l > 0 && e.name[l] & 0xC0 == 0x80 {
                                    l -= 1;
                                }
                            }
                            self.res_put(u8::from(e.is_dir));
                            self.res_u32(if e.is_dir { 0 } else { e.size });
                            self.res_put(l as u8);
                            for &c in &e.name[..l] {
                                self.res_put(c);
                            }
                        }
                    }
                }
            }
            0x25 => {
                let idx = (a(0) | (a(1) << 8)) as usize;
                self.close_file();
                let mut fp = [0u8; FPATH];
                let found = match (self.sel >= 0, self.entry(idx)) {
                    (true, Some(e)) if !e.is_dir && child_path(&self.path, &mut fp, sep, e).is_some() => Some(e.size),
                    _ => None,
                };
                match found {
                    None => st |= MMU_ERR,
                    Some(sz) => {
                        self.fpath = fp;
                        self.fsize = sz;
                        self.fpos = 0;
                        self.fopen = true;
                        self.res_u32(sz);
                    }
                }
            }
            0x26 => {
                let mut n = a(0) | (a(1) << 8);
                if !self.fopen {
                    st |= MMU_ERR;
                } else {
                    n = n.min(1024);
                    if self.fpos >= self.fsize {
                        st |= MMU_END;
                    } else {
                        n = n.min(self.fsize - self.fpos);
                        let mut tmp = [0u8; 1024];
                        let p = self.fpath;
                        usb_route(ROUTE_READ);
                        let rd_ok = host.read_at(&p[..slen(&p)], self.fpos, &mut tmp[..n as usize]);
                        usb_route(0);
                        if !rd_ok {
                            st |= MMU_ERR;
                        } else {
                            for &b in &tmp[..n as usize] {
                                self.res_put(b);
                            }
                            self.fpos += n;
                            if self.fpos >= self.fsize {
                                st |= MMU_END;
                            }
                        }
                    }
                }
            }
            0x27 => {
                let p = a(0) | (a(1) << 8) | (a(2) << 16) | (a(3) << 24);
                if !self.fopen {
                    st |= MMU_ERR;
                } else {
                    self.fpos = p.min(self.fsize);
                }
            }
            0x28 => self.close_file(),
            0x29 => {
                self.res_put(if self.sel < 0 { 0xFF } else { self.sel as u8 });
                self.res_put(u8::from(self.fopen));
                self.res_u32(self.fsize);
                self.res_u32(self.fpos);
                let mut i = 0;
                while i < slen(&self.path) && self.res_n < 300 {
                    let c = self.path[i];
                    self.res_put(c);
                    i += 1;
                }
                self.res_put(0);
            }
            _ => {}
        }
        st
    }
}

impl Default for MmUsb {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for MmUsb {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("MmUsb").field("sel", &self.sel).field("nent", &self.nent).field("fopen", &self.fopen).finish()
    }
}

/// 폴더 경로 + 구분 글자 + 항목 이름 → `out` (모자라면 `None`)
fn child_path(base: &[u8], out: &mut [u8], sep: u8, e: &UsbEnt) -> Option<()> {
    scopy(out, base);
    let mut n = slen(out);
    if n + 2 >= out.len() {
        return None;
    }
    out[n] = sep;
    n += 1;
    out[n] = 0;
    if n + slen(&e.name) + 1 >= out.len() {
        return None;
    }
    let nm = slen(&e.name);
    out[n..n + nm].copy_from_slice(&e.name[..nm]);
    out[n + nm] = 0;
    Some(())
}


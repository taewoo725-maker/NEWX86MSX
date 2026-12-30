// made in Kim.T.W. 수정일 : 2026-12-30
//! 파일 고르기 창 (9.0.23 `open_browser`) 의 UEFI 쪽: 넘겨받은 USB 서비스(또는 펌웨어 볼륨)로 폴더를 읽고 창(`shell::browse`)을 띄워 롬·디스크·카세트·하드·가상 하드 폴더를 고른다.
//! 창이 떠 있는 동안에도 기계는 계속 돈다(`tick`). 저장소 길(`Vol`)과 설정·진단 저장, 플로피·하드 되쓰기도 여기.
#![allow(unsafe_code)] // 메인 코어 전용 칸(`MainOnly`): 기다림 우편함·훅(`SYNC`·`HOOK` — 파일 서비스 트레이트 너머로 칸과 `tick` 을 날 포인터로 건넴)과 하드 캐시 둘(`HD`·`HD2`) — `HardDisk` 가 'static 참조로 쥐고 여러 곳에서 버려져 되돌려 받을 길이 필요함(P5 `BlockDev` 와 함께)

use crate::pickio::{self, Ans, Ask};
use crate::picklist::{self, Load};
use core::cell::RefCell;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use core::task::Poll;
use hal::BspToken;
use hal::uefi::gop::{Gop, ModeNow};
use io_boot::BlkClient;
use io_boot::{CH, Storage};
use io_svc::PostError;
use io_svc::blockio::{FlushState, ReadResult, WriteResult};
use io_svc::hdcache::HdCache;
use msx_core::fdc::FdcDrive;
use msx_core::ide::{Ide, Req, SectorIo};
use shell::act::Act;
use shell::browse::{self, Kind, Rows};
use shell::defdirs::DefDirs;
use shell::dircache::Cache;
use shell::doneroute::{
    BG_SAVE_TAG, DIRS_TAG, Owner, SET_TAG, SYNC_DEPTH, Sinks, SyncBox, bg_begin, bg_busy, bg_done,
    bg_take, classify, copy_done, dirs_done, hd_read_blocking, set_begin, set_busy, set_done,
    sync_tag,
};
use shell::font;
use shell::lang::{S, tr};
use shell::menu::{
    self, K_BACKSPACE, K_DEL, K_DOWN, K_ENTER, K_ESC, K_H, K_INS, K_LEFT, K_RIGHT, K_SPACE, K_TAB, K_UP, Listing,
};
use shell::overlay::{Canvas, DriveDd};
use shell::settings::{self, Settings};
use shell::toolwin::Txt;
/// F2 = 드라이브 고르기 (HID 키 번호)
const K_F2: u8 = 0x3B;
const K_F4: u8 = 0x3D;
const K_F1: u8 = 0x3A; // 정보 칸 (F6 은 전체 단축키 "슬롯 창")

/// 창을 그릴 화면: GOP·뒤 버퍼·직접 복사 여부. `clear` 면 창을 처음 그리기 전에 화면 전체를 검게(시작할 때 — 펌웨어 글자를 덮음).
pub struct Ui<'g> {
    pub gop: &'g Gop,
    pub mn: ModeNow,
    pub back: &'g mut [u32],
    pub direct: bool,
    /// 창 위 PC 마우스: `tick` 이 돌린 프레임에서 넣어 주면 고르기 창이 꺼내 씀. 없으면 `None`
    pub ptr: Option<&'g core::cell::Cell<Option<shell::toolwin::Ptr>>>,
    /// 팝업 창 뒤의 MSX 화면을 통째로 다시 그려 달라는 표시 (닫힌 풀다운·묻기 창·포인터 자국을 지움). `tick` 쪽이 꺼내 씀
    pub refresh: Option<&'g core::cell::Cell<bool>>,
    /// 선택창 뒤에 남겨 둘 슬롯 창 (슬롯 창에서 넘어왔을 때)
    pub behind: Option<Behind<'g>>,
}

/// 선택창 뒤에 남겨 둘 창: 카트리지 슬롯 · 디스크 · 하드 디스크 창
#[allow(clippy::large_enum_variant)] // 고르기 창 하나에 하나뿐 (스택 자리 하나)
pub enum BehindWin {
    Slot(shell::slotwin::SlotWin),
    Disk(shell::diskwin::DiskWin),
    Hard(shell::hardwin::HardWin),
    Tape(shell::tapewin::TapeWin),
    /// MIDI 전면창 (파일 고르기 동안 뒤에 그대로, 배율)
    Front(shell::midifront::FrontWin<'static>, u32),
}

impl BehindWin {
    fn draw(&mut self, cv: &mut Canvas<'_>) {
        match self {
            Self::Slot(w) => {
                w.draw(cv);
            }
            Self::Disk(w) => {
                w.draw(cv);
            }
            Self::Hard(w) => {
                w.draw(cv);
            }
            Self::Tape(w) => {
                w.draw(cv);
            }
            Self::Front(w, sc) => {
                w.draw(cv, &shell::font::SMALL, *sc);
            }
        }
    }
}

pub type Behind<'g> = &'g core::cell::RefCell<BehindWin>;

impl Ui<'_> {
    fn restore_behind(&self) {
        if let Some(r) = self.refresh {
            r.set(true);
        }
    }
    fn canvas(&mut self) -> Canvas<'_> {
        let n = (self.mn.w * self.mn.h) as usize;
        Canvas {
            buf: &mut self.back[..n],
            w: self.mn.w,
            h: self.mn.h,
            bgr: self.mn.bgr,
        }
    }
    /// 뒤 버퍼의 사각형 `(x0, y0, x1, y1)` 을 화면으로 — 화면과 다른 칸만 ([`show_changed`])
    fn show(&mut self, t: &BspToken, r: (u32, u32, u32, u32)) {
        show_changed(t, self.gop, &self.mn, self.direct, self.back, r);
    }
    /// 창 그리기 ([`shell::damage`]): 화면을 덮는 창이면 바뀐 곳만, 아니면 `draw` 가 돌려준 사각형 `(x0, y0, x1, y1)` 을 올림
    fn paint(
        &mut self,
        t: &BspToken,
        mut draw: impl FnMut(&mut Canvas<'_>) -> (u32, u32, u32, u32),
    ) {
        let mut r = (0, 0, 0, 0);
        match shell::damage::paint(&mut self.canvas(), |c| r = draw(c)) {
            Some(rs) => {
                for &q in rs.as_slice() {
                    self.show(t, q);
                }
            }
            None => self.show(t, r),
        }
        crate::usbled::redraw(); // 방금 올린 그림이 USB 표시등을 덮었을 수 있다 (그리기 한 번에 한 번)
    }
    /// 배율: 화면 높이 ÷ 540 (F10 메뉴와 같음)
    fn scale(&self) -> u32 {
        (self.mn.h / 540).max(1)
    }
}

/// 짧은 글 만들기 (창의 제목·메모 줄)
struct Line {
    b: [u8; 192],
    n: usize,
}

impl Line {
    fn new() -> Self {
        Self { b: [0; 192], n: 0 }
    }
    fn push(&mut self, s: &str) -> &mut Self {
        for ch in s.chars() {
            let mut e = [0u8; 4];
            let c = ch.encode_utf8(&mut e).as_bytes();
            if self.n + c.len() > self.b.len() {
                break;
            }
            self.b[self.n..self.n + c.len()].copy_from_slice(c);
            self.n += c.len();
        }
        self
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

/// 저장 결과 (`Vol::save`)
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SaveRes {
    Saved,
    /// 요청 상자가 가득 참
    Busy,
    NoFolder,
    NoSpace,
    Fail,
    /// 한 번에 모음 버퍼보다 큼
    TooBig,
    /// 장치·펌웨어 오류
    Usb,
    Timeout,
    /// 쓰기 보호(볼륨·장치)
    ReadOnly,
    /// 이 파일 시스템에는 쓸 수 없음(FAT12·펌웨어가 못 쓰는 exFAT 등)
    Fs,
    /// 쓴 뒤 다시 읽어 보니 다름
    Verify,
    /// 경로가 너무 길거나 쓸 수 없는 이름
    Path,
}

impl SaveRes {
    /// 알림 종류로 (성공이면 `None`)
    pub fn fail(self) -> Option<shell::wnote::Fail> {
        use shell::wnote::Fail;
        Some(match self {
            SaveRes::Saved => return None,
            SaveRes::Busy => Fail::Busy,
            SaveRes::NoFolder => Fail::NoFolder,
            SaveRes::NoSpace => Fail::NoSpace,
            SaveRes::Fail => Fail::Other,
            SaveRes::TooBig => Fail::TooBig,
            SaveRes::Usb => Fail::Usb,
            SaveRes::Timeout => Fail::Timeout,
            SaveRes::ReadOnly => Fail::ReadOnly,
            SaveRes::Fs => Fail::Fs,
            SaveRes::Verify => Fail::Verify,
            SaveRes::Path => Fail::Path,
        })
    }

    /// 화면 문구 (성공이면 "저장했습니다")
    pub fn text(self) -> &'static str {
        self.fail().map_or_else(|| tr(S::Saved), |f| f.text())
    }

    /// 결과를 처리한다: 성공이면 `true`, 실패면 화면 알림 띠(`shell::wnote`)와 시험판 진단 로그에 무엇을·왜 못 썼는지 남기고 `false`. emu 는 멈추지 않는다
    pub fn report(self, what: shell::wnote::What, path: &str) -> bool {
        let Some(f) = self.fail() else { return true };
        shell::wnote::post(what, f);
        crate::bootlog::diag_warn(format_args!(
            "write failed: {} {path}: {}",
            what.name(),
            f.name()
        ));
        false
    }

    /// 서비스 완료 상태 → 결과
    pub fn of_status(s: u8) -> SaveRes {
        match s {
            io_svc::status::OK => SaveRes::Saved,
            io_svc::status::NOT_FOUND => SaveRes::NoFolder,
            io_svc::status::NO_SPACE => SaveRes::NoSpace,
            io_svc::status::BAD_REQUEST => SaveRes::Path,
            io_svc::status::UNSUPPORTED => SaveRes::Fs,
            _ if io_boot::write_protected() => SaveRes::ReadOnly, // 장치가 쓰기 보호(감지 키 DATA PROTECT)라고 답했다
            _ => SaveRes::Usb,
        }
    }
}

/// 펌웨어 길에서 상태 저장을 프레임마다 쓰는 조각 크기 (9.0.23 `bgw_step` 과 같은 64 KiB)
pub const SAVE_STEP: usize = 64 << 10;

/// 메뉴가 파일을 고르고 읽는 저장소: 넘겨받은 USB 의 서비스(`Storage`) 또는 펌웨어 볼륨(`fwvol::FwVols`).
/// 같은 메뉴(`pick`·설정 창)가 두 길 모두에서 돌도록 폴더 목록·크기·범위 읽기·저장·키 입력만 이 모양으로 모았다. 목록은 `io_svc::dirent` 꾸러미.
pub trait Vol {
    /// 메뉴를 조작할 키보드가 있는가
    fn kbd_present(&mut self) -> bool;
    /// 새로 들어온 키보드 보고(HID 8 바이트) 하나
    fn key(&mut self) -> Option<[u8; 8]>;
    /// 폴더 `path`(빈 글 = 루트, `/` 구분)의 목록 꾸러미를 `out` 앞에 담고 바이트 수
    fn list(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> Option<usize>;
    /// `skip` 개를 건너뛴 다음 조각: `(담은 항목 수, 바이트 수, 더 남았나)`
    fn list_from(
        &mut self,
        tsc_hz: u64,
        path: &str,
        skip: u32,
        out: &mut [u8],
    ) -> Option<(u32, usize, bool)> {
        if skip != 0 {
            return None;
        }
        self.list(tsc_hz, path, out).map(|used| (0, used, false))
    }
    /// 파일 크기 (없으면 `None`)
    fn size(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> Option<u64>;
    /// `off` 부터 `len`(≤ `CH`) 바이트를 `out` 앞에 읽고 읽은 수. `tag` 는 서비스 요청 꼬리표
    fn read(
        &mut self,
        tsc_hz: u64,
        tag: u32,
        path: &str,
        off: u64,
        len: usize,
        out: &mut [u8],
    ) -> Option<usize>;
    /// 작은 파일(≤ 64 KiB) 통째 저장
    fn save(&mut self, tsc_hz: u64, path: &str, data: &[u8], out: &mut [u8]) -> SaveRes;
    /// 큰 파일(스크린샷·소리·영상·상태)을 통째 저장 (넘겨받은 USB 는 모음 버퍼로, 펌웨어 길은 그대로 `save`)
    fn save_big(&mut self, tsc_hz: u64, path: &str, data: &[u8], out: &mut [u8]) -> SaveRes {
        self.save(tsc_hz, path, data, out)
    }
    /// 큰 파일 저장을 **기다리지 않고** 시작한다(상태 저장). 그 뒤 끝날 때까지 프레임마다 [`Vol::save_step`] 을 부른다.
    /// 넘겨받은 USB 는 자료를 IO 코어의 모음 버퍼에 옮기고 쓰기만 맡긴다. 펌웨어 길은 여기서 할 일이 없다
    fn save_start(
        &mut self,
        _tsc_hz: u64,
        _path: &str,
        _data: &[u8],
        _out: &mut [u8],
    ) -> Result<(), SaveRes> {
        Ok(())
    }
    /// 저장 한 걸음: 끝났으면 결과. `off` 는 쓴 바이트 수(처음 0)이고, `path`·`data` 는 시작 때와 같아야 한다.
    /// 넘겨받은 USB 는 IO 코어의 완료만 보고, 펌웨어 길은 한 번에 [`SAVE_STEP`] 씩 쓴다(펌웨어 쓰기는 메인 코어에서만 할 수 있어 나눠 씀)
    fn save_step(&mut self, path: &str, data: &[u8], off: &mut usize) -> Option<SaveRes>;
    /// **지금 고른 볼륨**(메뉴·파일 관리자에서 고른 USB)에 통째로 저장한다 — `save`·`save_big` 는 에뮬레이터 자기 몫(설정·SRAM·스크린샷·상태)이라 늘 부팅 볼륨(0 번)에 쓴다. 볼륨이 하나뿐이면 같다
    fn save_cur(&mut self, tsc_hz: u64, path: &str, data: &[u8], out: &mut [u8]) -> SaveRes {
        self.save_big(tsc_hz, path, data, out)
    }
    /// 지금 고른 볼륨에 폴더를 만든다(부모는 있어야 함, 이미 폴더면 성공). 기본: 이 길은 못 함
    fn mkdir(&mut self, _tsc_hz: u64, _path: &str, _out: &mut [u8]) -> SaveRes {
        SaveRes::Fs
    }
    /// 지금 고른 볼륨의 파일을 지운다(폴더는 못 지움). 기본: 이 길은 못 함
    fn remove(&mut self, _tsc_hz: u64, _path: &str, _out: &mut [u8]) -> SaveRes {
        SaveRes::Fs
    }
    /// 메뉴가 만들 수 있는 경로 길이 한도
    fn path_max(&self) -> usize {
        menu::PATH_MAX
    }
    /// 넘겨받은 USB 서비스(펌웨어 길이면 `None`)
    fn storage(&mut self) -> Option<&mut Storage> {
        None
    }
    /// 볼륨 수·이름·지금 것·고르기 (여러 개일 때 메뉴가 볼륨 목록을 보여 줌)
    fn vol_count(&self) -> usize {
        1
    }
    fn vol_name(&self, _i: usize) -> &str {
        ""
    }
    fn vol_cur(&self) -> usize {
        0
    }
    fn vol_select(&mut self, _i: usize) {}
    /// 파일 고르기 창에 보이는 드라이브 수. 도구 창(파일 관리 등)이 쓰는 [`Vol::vol_count`] 와 따로다: 둘째 USB 는 고르기 창에서만 읽는다
    fn drives(&self) -> usize {
        self.vol_count()
    }
    /// 그 드라이브에서 창의 맨 위 폴더
    fn drive_root(&self, kind: Kind, vol: usize) -> &'static str {
        browse::root_of(kind, vol)
    }
}

/// 넘겨받은 USB 의 파일 고르기 창이 지금 보는 드라이브 (0 부팅, 1 둘째)
static PICK_DRIVE: AtomicUsize = AtomicUsize::new(0);

/// 이 경로가 둘째 USB 의 것인가 (읽기 전용 — 꽂은 디스크는 쓰기 방지, 저장은 거절된다)
pub fn read_only_path(path: &str) -> bool {
    path.starts_with(io_boot::DRIVE2)
}

/// 이 창에서 고를 수 있는 드라이브 수: 하드·가상 하드 창은 쓰기가 필요해 읽기 전용 드라이브를 뺀다
fn drive_count(st: &dyn Vol, kind: Kind) -> usize {
    if matches!(kind, Kind::Hard(_) | Kind::Vhd(_)) {
        st.vol_count()
    } else {
        st.drives()
    }
}

/// USB 를 넘겨받은 동안 창이 노트북 자판(PS/2)과 넘겨받지 않은 컨트롤러의 USB 자판도 듣기 위한 칸. 메인 코어만 만진다.
/// (넘겨받은 USB 서비스의 키 보고만 읽으면 노트북 자판으로는 파일 창을 닫을 수도 없다)
struct PcKeys {
    t: UnsafeCell<*const BspToken>,
    /// 눌림·뗌 보고를 담는 고리와 (넣을 자리, 꺼낼 자리)
    q: UnsafeCell<([[u8; 8]; 16], usize, usize)>,
    ps2: AtomicBool,
    /// PS/2: 바로 앞 바이트가 확장 접두(E0)였다
    ext: AtomicBool,
}

// SAFETY: 메인 코어(BSP)만 부른다 — 창과 시작 코드뿐이다.
unsafe impl Sync for PcKeys {}

static PC_KEYS: PcKeys = PcKeys {
    t: UnsafeCell::new(core::ptr::null()),
    q: UnsafeCell::new(([[0; 8]; 16], 0, 0)),
    ps2: AtomicBool::new(false),
    ext: AtomicBool::new(false),
};

/// 노트북 자판(PS/2)에서 지금 눌린 수식 키 (USB 보고의 수식 비트)
static PS2_MODS: AtomicU8 = AtomicU8::new(0);

/// 시작할 때 한 번 (메인 코어). `ps2` = 8042 자판이 있다
pub fn pc_keys_init(t: &BspToken, ps2: bool) {
    // SAFETY: 메인 코어만, 겹치는 빌림 없음.
    unsafe { *PC_KEYS.t.get() = core::ptr::from_ref(t) };
    PC_KEYS.ps2.store(ps2, Ordering::Relaxed);
}

fn pc_key() -> Option<[u8; 8]> {
    // SAFETY: 메인 코어만 부르고 이 함수 안에서만 빌린다. 토큰은 프로그램이 끝날 때까지 산다.
    let (t, q) = unsafe { ((*PC_KEYS.t.get()).as_ref()?, &mut *PC_KEYS.q.get()) };
    let (ring, head, tail) = q;
    if head == tail {
        let mut push = |r: [u8; 8]| {
            let next = (*head + 1) % ring.len();
            if next != *tail {
                ring[*head] = r;
                *head = next;
            }
        };
        let mut ext = PC_KEYS.ext.load(Ordering::Relaxed);
        let mut mods = PS2_MODS.load(Ordering::Relaxed);
        hal::uefi::ps2::poll(t, |b| {
            // Ctrl·Shift·Alt 는 보고의 수식 비트로 (창이 떠 있어도 LAlt+↑ 같은 단축키를 받으려고)
            if let Some((bit, down)) = menu::ps2_mod(ext, b) {
                ext = false;
                let m = if down { mods | bit } else { mods & !bit };
                if m != mods {
                    mods = m;
                    push([mods, 0, 0, 0, 0, 0, 0, 0]);
                }
                return;
            }
            let hid = menu::ps2_key(&mut ext, b);
            if hid != 0 {
                push([mods, 0, hid, 0, 0, 0, 0, 0]);
                push([mods, 0, 0, 0, 0, 0, 0, 0]);
            }
        });
        PC_KEYS.ext.store(ext, Ordering::Relaxed);
        PS2_MODS.store(mods, Ordering::Relaxed);
        hal::uefi::usbkbd::poll(t, |_, r| push(*r));
    }
    if head == tail {
        return None;
    }
    let r = ring[*tail];
    *tail = (*tail + 1) % ring.len();
    Some(r)
}

/// 그 경로의 USB 메모리가 지금 꽂혀 있는가 (부팅 USB 가 빠져 있어도 둘째 USB 는 읽는다)
pub(crate) fn readable(st: &Storage, path: &str) -> bool {
    if read_only_path(path) {
        st.second_present()
    } else {
        st.stick_present()
    }
}

impl Vol for Storage {
    /// 도구 창 목록의 이름: 빠져 있으면 그렇게 보인다
    fn vol_name(&self, i: usize) -> &str {
        if i > 0 {
            "USB 2"
        } else if self.stick_present() {
            "USB"
        } else {
            tr(S::UsbPulled)
        }
    }

    fn vol_cur(&self) -> usize {
        PICK_DRIVE.load(Ordering::Relaxed)
    }

    fn vol_select(&mut self, i: usize) {
        PICK_DRIVE.store(i.min(1), Ordering::Relaxed);
    }

    fn drives(&self) -> usize {
        if self.second_present() { 2 } else { 1 }
    }

    fn drive_root(&self, kind: Kind, vol: usize) -> &'static str {
        if vol == 0 {
            browse::root_of(kind, 0)
        } else {
            io_boot::DRIVE2
        }
    }

    fn kbd_present(&mut self) -> bool {
        Storage::has_keyboard(self)
            || PC_KEYS.ps2.load(Ordering::Relaxed)
            || hal::uefi::usbkbd::count() > 0
    }

    fn key(&mut self) -> Option<[u8; 8]> {
        self.poll_key_report().or_else(pc_key)
    }

    fn list(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> Option<usize> {
        if !readable(self, path) {
            return None; // USB 가 빠짐: 기다리지 않고 바로
        }
        self.list_from(tsc_hz, path, 0, out).map(|r| r.1)
    }

    fn list_from(
        &mut self,
        tsc_hz: u64,
        path: &str,
        skip: u32,
        out: &mut [u8],
    ) -> Option<(u32, usize, bool)> {
        if !readable(self, path) {
            read_failed("folder read", path, None, self.stick_present());
            return None;
        }
        let from = hal::time::tsc();
        // 가상 하드가 읽기 버퍼를 쓰는 동안은 "바쁨" 이 올 수 있다 — 실패가 아니라 조금 뒤 다시 건다 (최대 0.5 초)
        let d = loop {
            let tag = fresh_tag(1);
            if self.client().list(tag, path, skip).is_err() {
                read_failed("folder request", path, None, self.stick_present());
                return None;
            }
            let Some(d) = wait_done(self, tsc_hz, tag, out) else {
                read_failed("folder read", path, None, self.stick_present());
                return None;
            };
            if d.status != io_svc::status::BUSY || hal::time::tsc() > from + tsc_hz / 2 {
                break d;
            }
        };
        note_slow("list", path, from, tsc_hz);
        if d.status != io_svc::status::OK {
            read_failed("folder read", path, Some(d.status), self.stick_present());
        }
        (d.status == io_svc::status::OK).then(|| {
            let (count, more, used) = d.list_info();
            (count, used, more)
        })
    }

    fn size(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> Option<u64> {
        if !readable(self, path) {
            return None; // USB 가 빠짐: 기다리지 않고 바로
        }
        let from = hal::time::tsc();
        let d = loop {
            let tag = fresh_tag(3);
            self.client().ask_size(tag, path).ok()?;
            let d = wait_done(self, tsc_hz, tag, out)?;
            if d.status != io_svc::status::BUSY || hal::time::tsc() > from + tsc_hz / 2 {
                break d;
            }
        };
        note_slow("size", path, from, tsc_hz);
        (d.status == io_svc::status::OK).then_some(d.value)
    }

    fn read(
        &mut self,
        tsc_hz: u64,
        tag: u32,
        path: &str,
        off: u64,
        len: usize,
        out: &mut [u8],
    ) -> Option<usize> {
        if !readable(self, path) {
            return None; // USB 가 빠짐: 기다리지 않고 바로
        }
        let what = tag;
        let from = hal::time::tsc();
        let d = loop {
            let tag = fresh_tag(what);
            let mut tries = 0u32;
            while self.client().read(tag, path, off, len).is_err() {
                tries += 1;
                if tries > 1_000_000 {
                    return None;
                }
                core::hint::spin_loop();
            }
            let d = wait_done(self, tsc_hz, tag, out);
            // 가상 하드가 읽기 버퍼를 쓰는 동안은 "바쁨" 이 온다 — 실패가 아니라 다시 건다 (최대 0.5 초)
            if d.as_ref().is_none_or(|d| d.status != io_svc::status::BUSY)
                || hal::time::tsc() > from + tsc_hz / 2
            {
                break d;
            }
        };
        let ok = d.as_ref().is_some_and(|d| d.status == io_svc::status::OK);
        if !ok {
            read_failed(
                "file read",
                path,
                d.as_ref().map(|d| d.status),
                self.stick_present(),
            );
        }
        d.filter(|_| ok).map(|d| d.value as usize)
    }

    fn save(&mut self, tsc_hz: u64, path: &str, data: &[u8], out: &mut [u8]) -> SaveRes {
        if !self.stick_present() {
            return SaveRes::Usb; // USB 가 빠짐: 기다리지 않고 바로
        }
        io_boot::allow_writes();
        if data.len() > CH {
            return self.save_big(tsc_hz, path, data, out);
        }
        let tag = fresh_tag(7);
        match self.client().save(tag, path, data) {
            Ok(()) => {}
            Err(PostError::TooBig) => return SaveRes::Path, // 경로가 서비스 한도(PATH_MAX)보다 김
            Err(PostError::Busy) => return SaveRes::Busy,
        }
        let from = hal::time::tsc();
        let d = wait_done(self, tsc_hz, tag, out);
        note_slow("save", path, from, tsc_hz);
        match d {
            Some(d) => SaveRes::of_status(d.status),
            None => SaveRes::Timeout,
        }
    }

    fn mkdir(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> SaveRes {
        if !self.stick_present() {
            return SaveRes::Usb; // USB 가 빠짐: 기다리지 않고 바로
        }
        io_boot::allow_writes();
        let tag = fresh_tag(8);
        match self.client().mkdir(tag, path) {
            Ok(()) => {}
            Err(PostError::TooBig) => return SaveRes::Path,
            Err(PostError::Busy) => return SaveRes::Busy,
        }
        match wait_done(self, tsc_hz, tag, out) {
            Some(d) => SaveRes::of_status(d.status),
            None => SaveRes::Timeout,
        }
    }

    fn remove(&mut self, tsc_hz: u64, path: &str, out: &mut [u8]) -> SaveRes {
        if !self.stick_present() {
            return SaveRes::Usb; // USB 가 빠짐: 기다리지 않고 바로
        }
        io_boot::allow_writes();
        let tag = fresh_tag(9);
        match self.client().remove(tag, path) {
            Ok(()) => {}
            Err(PostError::TooBig) => return SaveRes::Path,
            Err(PostError::Busy) => return SaveRes::Busy,
        }
        match wait_done(self, tsc_hz, tag, out) {
            Some(d) => SaveRes::of_status(d.status),
            None => SaveRes::Timeout,
        }
    }

    /// 모음 버퍼에 64 KiB 씩 넣고 한 번에 저장(끊겨도 옛것 또는 새것)
    fn save_big(&mut self, tsc_hz: u64, path: &str, data: &[u8], scratch: &mut [u8]) -> SaveRes {
        if !self.stick_present() {
            return SaveRes::Usb; // USB 가 빠짐: 기다리지 않고 바로
        }
        let _quiet = HookPause::new();
        if let Err(e) = stage_fill(self, tsc_hz, data, scratch) {
            return e;
        }
        let tag = fresh_tag(399);
        match self.client().commit(tag, path, data.len() as u64) {
            Ok(()) => {}
            Err(PostError::TooBig) => return SaveRes::Path,
            Err(PostError::Busy) => return SaveRes::Busy,
        }
        // 수 MB 를 USB 에 쓰므로 넉넉히 기다린다
        match wait_secs(self, tsc_hz, tag, scratch, 120) {
            Some(d) => SaveRes::of_status(d.status),
            None => SaveRes::Timeout,
        }
    }

    fn save_start(
        &mut self,
        tsc_hz: u64,
        path: &str,
        data: &[u8],
        scratch: &mut [u8],
    ) -> Result<(), SaveRes> {
        if !self.stick_present() {
            return Err(SaveRes::Usb); // USB 가 빠짐: 기다리지 않고 바로
        }
        let _quiet = HookPause::new();
        stage_fill(self, tsc_hz, data, scratch)?;
        match self.client().commit(BG_SAVE_TAG, path, data.len() as u64) {
            Ok(()) => {
                bg_begin();
                Ok(())
            }
            Err(PostError::TooBig) => Err(SaveRes::Path),
            Err(PostError::Busy) => Err(SaveRes::Busy),
        }
    }

    fn save_step(&mut self, _path: &str, _data: &[u8], _off: &mut usize) -> Option<SaveRes> {
        // 완료는 보통 `pump` 가 꺼내 적어 두지만, 기다리는 동안 `pump` 가 안 도는 자리(끝낼 때)에서도 되게 여기서도 꺼낸다
        match bg_take() {
            Some(s) => Some(SaveRes::of_status(s)),
            None if bg_busy() => None,
            None => Some(SaveRes::Usb), // 건 것이 없다
        }
    }

    fn storage(&mut self) -> Option<&mut Storage> {
        Some(self)
    }
}

/// SRAM 저장을 **걸어만 두고** 돌아온다 (모음 버퍼에 옮긴 뒤 파일 쓰기는 IO 코어가). 결과는 `doneroute::sram_take`.
pub fn sram_post(
    st: &mut Storage,
    tsc_hz: u64,
    path: &str,
    data: &[u8],
    scratch: &mut [u8],
) -> Result<(), SaveRes> {
    if !st.stick_present() {
        return Err(SaveRes::Usb);
    }
    let _quiet = HookPause::new();
    stage_fill(st, tsc_hz, data, scratch)?;
    match st
        .client()
        .commit(shell::doneroute::SRAM_TAG, path, data.len() as u64)
    {
        Ok(()) => {
            shell::doneroute::sram_begin();
            Ok(())
        }
        Err(PostError::TooBig) => Err(SaveRes::Path),
        Err(PostError::Busy) => Err(SaveRes::Busy),
    }
}

/// 큰 파일을 IO 코어의 모음 버퍼에 64 KiB 씩 넣는다 (옮기기만 — 파일 쓰기는 뒤의 commit)
fn stage_fill(
    st: &mut Storage,
    tsc_hz: u64,
    data: &[u8],
    scratch: &mut [u8],
) -> Result<(), SaveRes> {
    io_boot::allow_writes();
    for (k, part) in data.chunks(CH).enumerate() {
        let tag = fresh_tag(400 + (k as u32 & 0xFF));
        let mut tries = 0u32;
        while let Err(e) = st.client().append(tag, (k * CH) as u64, part) {
            tries += 1;
            if e == PostError::TooBig || tries > 1_000_000 {
                return Err(SaveRes::Busy);
            }
            core::hint::spin_loop();
        }
        match wait_done(st, tsc_hz, tag, scratch) {
            Some(d) if d.status == io_svc::status::OK => {}
            Some(d) if d.status == io_svc::status::NO_SPACE => return Err(SaveRes::TooBig), // 모음 버퍼보다 큼
            Some(_) => return Err(SaveRes::Usb),
            None => return Err(SaveRes::Timeout),
        }
    }
    Ok(())
}

/// 입력에서 새로 눌린 키 하나(HID 사용 번호), 없으면 0
fn next_key(st: &mut dyn Vol, prev: &mut [u8; 8], hot: &mut PickHot) -> u8 {
    crate::usbled::tick();
    if hot.act.is_some() {
        return 0; // 단축키를 받았다: 창이 닫힌다
    }
    while let Some(r) = st.key() {
        let old = core::mem::replace(prev, r);
        // 단축키를 창보다 먼저 (9.0.23 `key_event`)
        if let Some(h) = hot.keys.as_mut() {
            let (mut eat, mut got) = (false, None);
            shell::keys::usb_diff(&old, &r, |k, p| match h.ev(k, p) {
                shell::keys::Hot::Pass => {}
                shell::keys::Hot::Eat => eat = true,
                shell::keys::Hot::Act(a) => {
                    eat = true;
                    got = got.or(Some(a));
                }
            });
            match got {
                Some(Act::VolUp) => PICK_VOL.store(1, Ordering::Relaxed),
                Some(Act::VolDown) => PICK_VOL.store(2, Ordering::Relaxed),
                Some(Act::Mute) => PICK_VOL.store(3, Ordering::Relaxed),
                Some(a) => {
                    hot.act = Some(a);
                    return 0;
                }
                None => {}
            }
            if eat {
                continue;
            }
        }
        let k = menu::new_press(&old, &r);
        // 윈도우+H = 이 화면의 설명
        if k == 0x0B && r[0] & 0x88 != 0 {
            return K_HELP;
        }
        if k != 0 {
            return k;
        }
    }
    0
}

/// [`next_key`] 가 윈도우+H 를 알리는 값 (USB 키 번호에 없는 값)
const K_HELP: u8 = 0xFF;

/// 고르기 창 위에 그 화면의 설명 (윈도우+H·Esc 로 닫음, MSX 는 계속 돈다). 닫으면 앞 그림을 그대로 되돌림
#[allow(clippy::too_many_arguments)]
fn pick_help(
    t: &BspToken,
    ui: &mut Ui<'_>,
    st: &mut dyn Vol,
    prev: &mut [u8; 8],
    hot: &mut PickHot,
    mut tick: Option<Tick<'_>>,
    save: &mut &'static mut [u32],
    topic: u8,
) {
    let (w, h) = (ui.mn.w, ui.mn.h);
    let n = (w * h) as usize;
    if save.len() < n {
        let Some(b) = hal::uefi::alloc_u32(t, n, false) else {
            return;
        };
        *save = b;
    }
    save[..n].copy_from_slice(&ui.back[..n]);
    let mut hv = shell::helpview::HelpView::screen(usize::from(topic - 1));
    // 팝업 자리와, 팝업 뒤에서 되살려야 하는 곳 (MSX 화면이 바뀐 곳)
    let mut pop = (0, 0, 0, 0);
    let mut under: Option<(u32, u32, u32, u32)> = None;
    let mut redraw = true;
    loop {
        if core::mem::take(&mut redraw) {
            pop = help_popup(ui, t, &mut hv, &save[..n], pop, under.take());
        }
        match next_key(st, prev, hot) {
            K_HELP => break,
            0 if hot.act.is_some() => break,
            0 => {
                if let Some(f) = tick.as_deref_mut()
                    && let Some(r) = f(st, &mut *ui.back)
                {
                    under = Some(r);
                    redraw = true;
                }
            }
            k => {
                if let Some(key) = shell::overlay::Key::from_hid(k) {
                    redraw = true;
                    if hv.key(key) {
                        break;
                    }
                }
            }
        }
    }
    ui.back[..n].copy_from_slice(&save[..n]);
    ui.show(t, (0, 0, w, h));
    ui.restore_behind();
}

/// 팝업 도움말 한 번: 팝업 자리와 `under`(MSX 화면이 덮어쓴 곳)를 창 그림 `save` 로 되돌리고 팝업을 다시 그려 올린다. 돌려줌 = 팝업 자리
fn help_popup(
    ui: &mut Ui<'_>,
    t: &BspToken,
    hv: &mut shell::helpview::HelpView,
    save: &[u32],
    pop: (u32, u32, u32, u32),
    under: Option<(u32, u32, u32, u32)>,
) -> (u32, u32, u32, u32) {
    let w = ui.mn.w;
    for r in [under, Some(pop)].into_iter().flatten() {
        for y in r.1..r.3.min(ui.mn.h) {
            let a = (y * w + r.0) as usize;
            let b = (y * w + r.2.min(w)) as usize;
            if a < b {
                ui.back[a..b].copy_from_slice(&save[a..b]);
            }
        }
    }
    let q = hv.draw_popup(&mut ui.canvas());
    let up = under.map_or(q, |r| (r.0.min(q.0), r.1.min(q.1), r.2.max(q.2), r.3.max(q.3)));
    ui.show(t, up);
    crate::usbled::redraw();
    q
}

/// 탐색기가 떠 있는 동안 단축키를 창보다 먼저 받는 거르개와 받은 단축키 (9.0.23 `key_event`)
#[derive(Default)]
pub struct PickHot {
    /// 거르개 (없으면 창이 키를 모두)
    pub keys: Option<shell::keys::HotKeys>,
    /// 받은 단축키 — 창을 닫고 부르는 쪽이 할 일
    pub act: Option<Act>,
}

/// 탐색기를 둔 채 할 음량 단축키 (0 없음 · 1 올림 · 2 내림 · 3 무음) — 창의 `tick` 이 가져가 바로 한다
static PICK_VOL: AtomicU8 = AtomicU8::new(0);

/// 탐색기가 받은 음량·무음 단축키 (가져가면 지움)
pub fn take_vol() -> Option<Act> {
    match PICK_VOL.swap(0, Ordering::Relaxed) {
        1 => Some(Act::VolUp),
        2 => Some(Act::VolDown),
        3 => Some(Act::Mute),
        _ => None,
    }
}

/// 창이 떠 있는 동안 MSX 한 프레임을 마친 때 (TSC) — 창의 느린 일(USB 한 조각 읽기)은 프레임 바로 뒤에만 해서 다음 프레임을 밀지 않게
static FRAME_AT: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// 창의 `tick` 이 MSX 한 프레임을 돌린 바로 뒤에 부른다
pub fn frame_done() {
    FRAME_AT.store(hal::time::tsc(), Ordering::Relaxed);
}

/// 뒤 버퍼의 `r`(x0, y0, x1, y1) 가운데 **화면과 다른 칸만** 올린다 ([`shell::tiles`]). 창을 통째로 다시 그려도 바뀐 곳만 올라간다
pub fn show_changed(
    t: &BspToken,
    gop: &Gop,
    mn: &ModeNow,
    direct: bool,
    back: &mut [u32],
    r: (u32, u32, u32, u32),
) {
    let rs = shell::tiles::changed(back, mn.w, mn.h, r, hal::uefi::gop::uploads());
    for &q in rs.as_slice() {
        if direct {
            hal::uefi::gop::direct_copy(mn, back, mn.w, q);
        } else {
            gop.blt(t, back, mn.w, q);
        }
    }
    shell::tiles::done(hal::uefi::gop::uploads());
}

/// 그린 탐색기 그림 층에서 아무것도 안 그린 화소 (위 8 비트가 켜짐 — 그리기는 늘 위 8 비트를 0 으로 쓴다)
const LAYER_EMPTY: u32 = 0xFF00_0000;

/// 탐색기 그림 층의 사각형 `r`(x0, y0, x1, y1)을 뒤 버퍼에 얹는다: 그린 화소만 (그 밖은 아래 MSX 화면 그대로)
fn lay(back: &mut [u32], layer: &[u32], w: u32, r: (u32, u32, u32, u32)) {
    for y in r.1..r.3 {
        let row = (y * w) as usize;
        let (a, b) = (row + r.0 as usize, row + r.2 as usize);
        let (Some(dst), Some(src)) = (back.get_mut(a..b), layer.get(a..b)) else {
            return;
        };
        for (d, &p) in dst.iter_mut().zip(src) {
            if p >> 24 == 0 {
                *d = p;
            }
        }
    }
    shell::damage::touched(back);
}

/// 부를 때마다 다른 꼬리표 (아래 12비트 = 무슨 일인지, 위 = 번호). 번호가 늘 같으면 포기한 요청의 늦은 답을 다음 요청의 답으로 받아
/// 다른 파일의 크기·내용이 들어오거나 못 한 저장이 "됨"으로 보였다 (2026-12-30 점검)
fn fresh_tag(what: u32) -> u32 {
    static N: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    sync_tag(N.fetch_add(1, core::sync::atomic::Ordering::Relaxed) << 12 | what & 0xFFF)
}

/// 서비스 요청 `tag`([`fresh_tag`]) 하나가 끝나길 기다린다. 시간 초과(약 5 초)면 `None`.
/// 시험판 기록: 한 프레임보다 오래 기다린 부탁이 무엇이었는지 (`usb slow` 줄에는 번호만 남음)
fn note_slow(what: &str, path: &str, from: u64, tsc_hz: u64) {
    let ms = (hal::time::tsc() - from) / (tsc_hz / 1000).max(1);
    if ms >= 16 {
        crate::bootlog::diag_note(format_args!("! usb slow: {what} \"{path}\" {ms} ms"));
    }
}

fn wait_done(st: &mut Storage, tsc_hz: u64, tag: u32, out: &mut [u8]) -> Option<io_svc::Done> {
    wait_secs(st, tsc_hz, tag, out, 5)
}

/// 서비스 요청 `tag` 하나가 끝나길 `secs` 초까지 기다린다.
fn wait_secs(
    st: &mut Storage,
    tsc_hz: u64,
    tag: u32,
    out: &mut [u8],
    secs: u64,
) -> Option<io_svc::Done> {
    let from = hal::time::tsc();
    crate::bootlog::usb_wait(true);
    let (d, ran) = wait_spin(st, tsc_hz, tag, out, secs);
    crate::bootlog::usb_wait(false);
    // 한 프레임보다 오래 걸린 부탁은 남긴다 (기다림 훅이 없었으면 그만큼 MSX·화면이 멈췄음)
    let ms = (hal::time::tsc() - from) / (tsc_hz / 1000).max(1);
    if ms >= 16 {
        let who = if ran {
            "MSX kept running"
        } else {
            "main core waited"
        };
        crate::bootlog::diag_note(format_args!(
            "! usb slow: request {} status {} took {ms} ms ({who})",
            d.as_ref().map_or(0, |d| d.tag),
            d.as_ref().map_or(255, |d| d.status)
        ));
    }
    d
}

/// 실패한 부탁은 무엇이든 남긴다 (없는 파일 찾기·바쁨은 보통 일).
/// 부팅 기록 쓰기의 실패는 `bootlog` 가 따로 남긴다 — 여기서 또 남기면 새 줄이 생겨 다시 쓰고 또 실패하는 고리가 된다.
fn note_bad(d: &io_svc::Done) {
    static RECS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if matches!(classify(d.tag), Owner::Bootlog)
        || matches!(
            d.status,
            io_svc::status::OK | io_svc::status::NOT_FOUND | io_svc::status::BUSY
        )
    {
        return;
    }
    // UEFI 변수에는 처음 20 번만
    if RECS.fetch_add(1, core::sync::atomic::Ordering::Relaxed) < 20 {
        crate::bootlog::rec(format_args!("usb req {} st={}", d.tag, d.status));
    }
    crate::bootlog::diag_note(format_args!(
        "! usb request {} failed: status {}",
        d.tag, d.status
    ));
}

/// 답을 기다리는 요청의 우편함 (메인 코어 전용). `out` = 자리마다 읽기 자료를 받을 호출자의 칸
struct SyncMail {
    boxed: SyncBox,
    out: [(*mut u8, usize); SYNC_DEPTH],
}

static SYNC: MainOnly<SyncMail> = MainOnly(UnsafeCell::new(SyncMail {
    boxed: SyncBox::new(),
    out: [(core::ptr::null_mut(), 0); SYNC_DEPTH],
}));

/// 우편함을 잠깐 연다
fn mail<R>(f: impl FnOnce(&mut SyncMail) -> R) -> R {
    // SAFETY: 메인 코어 한 줄기만 만지고, `f` 안에서는 우편함을 다시 열지 않는다
    f(unsafe { &mut *SYNC.0.get() })
}

/// `tag` 를 기다리기 시작한다. `out` 은 [`sync_end`] 까지 부른 쪽이 만지지 않는다
fn sync_begin(tag: u32, out: &mut [u8]) -> bool {
    mail(|m| {
        let Some(i) = m.boxed.begin(tag) else {
            return false;
        };
        m.out[i] = (out.as_mut_ptr(), out.len());
        true
    })
}

/// 완료 하나를 보여 준다: 기다리는 것이면 읽기 자료를 그 호출자의 칸에 옮기고 `true`
fn sync_offer(d: &io_svc::Done, data: &[u8]) -> bool {
    mail(|m| {
        let Some(i) = m.boxed.offer(d) else {
            return false;
        };
        let (p, len) = m.out[i];
        let n = d.data_len().min(len).min(data.len());
        // SAFETY: `p`..`p+len` 은 [`sync_end`] 까지 살아 있는 호출자의 칸이고 그동안 아무도 빌려 쓰지 않는다
        unsafe { core::ptr::copy(data.as_ptr(), p, n) };
        true
    })
}

fn sync_take() -> Option<io_svc::Done> {
    mail(|m| m.boxed.take())
}

fn sync_end() {
    mail(|m| m.boxed.end());
}

/// 답을 기다리는 요청이 있는가 — 그동안 돌리는 프레임에서는 또 기다리는 일(SRAM 저장)을 미룬다
pub fn sync_waiting() -> bool {
    mail(|m| m.boxed.waiting())
}

type Rect = (u32, u32, u32, u32);
/// 수명을 지운 [`Tick`] 의 몸 ([`HookGuard`] 가 사는 동안만 부름)
type TickBody = dyn FnMut(&mut dyn Vol, &mut [u32]) -> Option<Rect> + 'static;

/// 탐색기 창 밑에 얹을 그림
#[derive(Clone, Copy)]
enum Over {
    /// 아직 창을 안 그림: 바뀐 곳을 그대로 올림
    None,
    /// 창 그림 층을 바뀐 곳에 다시 얹어 올림
    Layer(*const u32, usize),
    /// 층 없이 뒤 버퍼에 바로 그리는 창: 화면에는 안 올리고 창을 다시 그려 달라고 함
    Direct,
}

/// 기다리는 동안 MSX 를 돌리는 **기다림 훅** — 파일 고르기 창이 자기 `tick` 과 화면을 걸어 둔다
#[derive(Clone, Copy)]
struct Hook {
    tick: *mut TickBody,
    /// `tick` 이 돌려준 바뀐 곳을 올릴 화면. `None` = `tick` 이 화면까지 스스로 올림 ([`while_waiting`])
    screen: Option<HookScreen>,
    over: Over,
}

#[derive(Clone, Copy)]
struct HookScreen {
    back: *mut u32,
    back_len: usize,
    t: *const BspToken,
    gop: *const Gop,
    mn: ModeNow,
    direct: bool,
}

struct Hooks {
    hook: Option<Hook>,
    /// `tick` 이 도는 중 — 훅이 불렀든 창이 직접 불렀든 (그 안의 기다림은 다시 부르지 않음)
    running: bool,
    /// 훅을 쓰지 않는 구간의 수 (큰 저장의 모음 버퍼를 쓰는 동안)
    paused: u32,
    redraw: bool,
}

static HOOK: MainOnly<Hooks> = MainOnly(UnsafeCell::new(Hooks {
    hook: None,
    running: false,
    paused: 0,
    redraw: false,
}));

fn hooks<R>(f: impl FnOnce(&mut Hooks) -> R) -> R {
    // SAFETY: 메인 코어 한 줄기만 만지고, `f` 안에서는 다시 열지 않는다
    f(unsafe { &mut *HOOK.0.get() })
}

/// 버려질 때 훅을 뗀다
struct HookGuard;

impl Drop for HookGuard {
    fn drop(&mut self) {
        hooks(|h| (h.hook, h.redraw) = (None, false));
    }
}

/// 버려질 때까지 훅을 쉰다. 모음 버퍼는 하나뿐이라, 채우는 사이에 기계를 돌리면 X86 Multimedia 의 큰 쓰기가 덮을 수 있다
struct HookPause;

impl HookPause {
    fn new() -> Self {
        hooks(|h| h.paused += 1);
        Self
    }
}

impl Drop for HookPause {
    fn drop(&mut self) {
        hooks(|h| h.paused -= 1);
    }
}

/// `body` 가 파일 서비스의 답을 기다리는 동안 `tick` 을 불러 MSX 를 계속 돌린다. `tick` 은 화면을 스스로 올리고 `None` 을 돌려준다.
/// 이미 걸린 훅이 있으면(파일 고르기 창 안) 그대로 둔다
pub fn while_waiting<R>(tick: Tick<'_>, body: impl FnOnce() -> R) -> R {
    if hooks(|h| h.hook.is_some()) {
        return body();
    }
    // SAFETY: 수명만 지운다 — 훅은 `_hook` 이 버려질 때(이 함수를 나갈 때) 떼므로 `tick` 보다 오래 남지 않는다
    let p = unsafe { core::mem::transmute::<Tick<'_>, *mut TickBody>(tick) };
    let k = Hook {
        tick: p,
        screen: None,
        over: Over::None,
    };
    hooks(|h| h.hook = Some(k));
    let _hook = HookGuard;
    body()
}

fn hook_over(over: Over) {
    hooks(|h| {
        if let Some(k) = h.hook.as_mut() {
            k.over = over;
        }
    });
}

/// 훅이 걸려 있으면 한 번 부른다 (때가 됐으면 MSX 한 프레임과 소리, 아니면 잠깐 쉼)
fn run_wait_hook(st: &mut Storage) -> bool {
    let Some(k) = hooks(|h| {
        if h.running || h.paused != 0 {
            None
        } else {
            h.hook
        }
    }) else {
        return false;
    };
    hooks(|h| h.running = true);
    crate::bootlog::usb_wait(false); // 이 안에서 멈추면 USB 기다림이 아님
    // SAFETY: 훅은 `HookGuard` 가 사는 동안만 걸려 있어 `tick`·뒤 버퍼·`t`·`gop` 가 살아 있다. 지금 창은 파일 서비스 부름 안이라 그것들을 쓰고 있지 않다
    let tick = unsafe { &mut *k.tick };
    let Some(s) = k.screen else {
        let _ = tick(st, &mut []);
        crate::bootlog::usb_wait(true);
        hooks(|h| h.running = false);
        return true;
    };
    // SAFETY: 위와 같다
    let (back, t, gop) = unsafe {
        (
            core::slice::from_raw_parts_mut(s.back, s.back_len),
            &*s.t,
            &*s.gop,
        )
    };
    if let Some(r) = tick(st, &mut *back) {
        let show = match k.over {
            Over::None => true,
            Over::Layer(p, len) => {
                // SAFETY: 창 그림 층(`Persist::layer`)은 창이 닫힌 뒤에도 남는 페이지이고 기다리는 동안에는 아무도 안 그린다
                lay(
                    back,
                    unsafe { core::slice::from_raw_parts(p, len) },
                    s.mn.w,
                    r,
                );
                true
            }
            Over::Direct => {
                hooks(|h| h.redraw = true);
                false
            }
        };
        if show {
            show_changed(t, gop, &s.mn, s.direct, back, r);
            crate::usbled::redraw();
        }
    }
    crate::bootlog::usb_wait(true);
    hooks(|h| h.running = false);
    true
}

/// 자기 꼬리표 `tag` 의 완료만 돌려준다. 완료 큐는 [`pump`] 만 비우고, 자기 것은 우편함으로 받는다. 기다리는 동안 [`run_wait_hook`] 이
/// 걸려 있으면 MSX 가 계속 돈다. 돌려주는 값의 둘째 = 훅을 한 번이라도 돌렸나
fn wait_spin(
    st: &mut Storage,
    tsc_hz: u64,
    tag: u32,
    out: &mut [u8],
    secs: u64,
) -> (Option<io_svc::Done>, bool) {
    if !sync_begin(tag, out) {
        return (None, false);
    }
    let start = hal::time::tsc();
    let mut end = start + tsc_hz * secs;
    let mut ran = false;
    let got = loop {
        crate::usbled::tick();
        pump(st, None, None);
        if let Some(d) = sync_take() {
            break Some(d);
        }
        let now = hal::time::tsc();
        if bg_busy() && now < start + tsc_hz * 120 {
            end = end.max(now + tsc_hz * secs); // 내 요청은 상태 저장 뒤에 줄 서 있다
        }
        if now > end {
            crate::bootlog::rec(format_args!(
                "usb request: no answer for {secs} s (stick present {})",
                st.stick_present()
            ));
            crate::bootlog::diag_note(format_args!(
                "! usb request: no answer for {secs} s (stick present {})",
                st.stick_present()
            ));
            break None;
        }
        if run_wait_hook(st) {
            ran = true;
        } else {
            core::hint::spin_loop();
        }
    };
    sync_end();
    (got, ran)
}

/// 목록·파일 읽기가 실패한 자리를 기록에 남긴다 (LOG 파일과, USB 가 죽어 못 쓸 때를 위해 UEFI 변수에도).
/// `status` = `io_svc::status` 번호, `None` = 부탁을 못 했거나 IO 코어가 답이 없음
/// 전송 상태 한 줄을 UEFI 변수와 기록에 남긴다 (시험판, 처음 6 번)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

pub(crate) fn read_failed(what: &str, path: &str, status: Option<u8>, present: bool) {
    let code = status.map_or(-1, i32::from);
    // 짧은 기록 줄(120 바이트)은 경로 끝(파일·폴더 이름)이 남게 뒤쪽만
    let mut cut = path.len().saturating_sub(60);
    while !path.is_char_boundary(cut) {
        cut += 1;
    }
    crate::bootlog::rec(format_args!(
        "{what} fail st={code} stick={} ..{}",
        u8::from(present),
        &path[cut..]
    ));
    crate::bootlog::diag_note(format_args!(
        "! {what} failed: status {code} (stick present {present}) path \"{path}\""
    ));
    // 시험판: 멈춘 순간의 전송 상태·오류 코드 (처음 6 번)
}

/// 창이 떠 있는 동안 기계를 한 프레임씩 돌리는 부름(§8-25): 부르면 때가 됐을 때 한 프레임 돌리고, 그 사이 화면에서 바뀐 칸을 돌려준다.
/// (저장소와 뒤 버퍼는 창이 쓰고 있으므로 인자로 다시 건네준다 — 넘겨받은 USB 가 필요하면 `Vol::storage()`)
pub type Tick<'a> = &'a mut dyn FnMut(&mut dyn Vol, &mut [u32]) -> Option<(u32, u32, u32, u32)>;

/// 메뉴에서 고른 것.
pub enum Pick {
    /// 롬: `cart_buf` 앞에 읽어 둠. `forced` = 사용자가 종류를 직접 골랐다(F4 풀다운 또는 DB 에 없는 롬에서 물은 것) — 그 종류로 꽂고 DB 는 안 봄
    Cart {
        path_len: usize,
        size: usize,
        forced: Option<msx_core::cart::Mapper>,
    },
    /// 디스크 이미지(`.dsk`): 따로 잡은 메모리에 읽어 둠
    Disk {
        path_len: usize,
        size: usize,
        buf: &'static mut [u8],
    },
    /// 하드디스크 이미지만 골랐다(`Extra::hard` 에 있음)
    Hard,
}

/// 가상 하드 폴더 설정 창을 바로 열 폴더 (볼륨 `vol` 안 경로 `/` 구분, 용량·형식은 창에 미리 채울 값)
pub struct VhdOpen {
    pub vol: usize,
    pub path: [u8; io_svc::PATH_MAX],
    pub len: usize,
    pub mb: u32,
    pub kind: i32,
}

/// 메뉴에서 같이 고른 것: 드라이브 B 이미지, 하드디스크 이미지(IDE)
pub struct Extra {
    /// 아무것도 고르지 않고 Esc 로 닫았음
    pub cancelled: bool,
    /// 단축키 거르개와 받은 단축키 (부르는 쪽이 켜고, 닫힌 뒤 받은 것을 가져감)
    pub hot: PickHot,
    /// 어느 창인가 (롬 슬롯·드라이브·카세트·하드·가상 하드 — 9.0.23 `browse_slot`)
    pub kind: Kind,
    pub disk_b: Option<DiskImg>,
    pub path_b: [u8; io_svc::PATH_MAX],
    /// 하드디스크 이미지: (경로 길이, 크기). 읽어 두지 않고 쓸 때 USB 에서 섹터 단위로 읽는다.
    pub hard: Option<(usize, u64)>,
    pub path_h: [u8; io_svc::PATH_MAX],
    /// 카세트 테이프(`.cas`): 읽어 둔 내용(`size`) + 녹음용 여유가 붙은 메모리
    pub tape: Option<DiskImg>,
    pub path_t: [u8; io_svc::PATH_MAX],
    /// 가상 하드 폴더의 설정 파일 `X86MSX.VHD` 로 고른 경로 길이 (경로는 `path_v`) — 그 폴더를 가상 하드로 연결한다 (9.0.23 가상 하드 폴더 고르기)
    pub vhd: Option<usize>,
    pub path_v: [u8; io_svc::PATH_MAX],
    /// 그 설정 파일의 앞 127 바이트 (`Size=`·`Format=` 줄 — `msx_core::vhd::cfg_parse`)
    pub cfg_v: [u8; 128],
    pub cfg_len: usize,
    /// 가상 하드 드라이브(C~H = 0~5)의 폴더를 고르는 창으로 연 것 (실행 중 연결, 9.0.23 `open_vhd_browser`): 이때 Del 은 그 드라이브 연결 끊기(`vhd_del`)
    pub vhd_slot: Option<u8>,
    /// 가상 하드 폴더 고르기 창에서 Del 을 눌러 닫았다 (연결 끊기)
    pub vhd_del: bool,
    /// 가상 하드 폴더 창에서 저장하며 폴더가 커서 용량을 올렸다: (원래 MB, 올린 MB) — 연결한 뒤 부르는 쪽이 알림 (9.0.23 `vb_raise_from`)
    pub vhd_raise: Option<(u32, u32)>,
    /// 가상 하드 폴더 창을 이 폴더의 설정 창부터 연다 (용량 부족 안내 창의 [설정 열기], 9.0.23 `vn_open_settings`)
    pub vhd_open: Option<VhdOpen>,
    /// 그 폴더가 있는 볼륨 번호 (`Vol::vol_cur` — 0 = 부팅 USB, 1 이상 = 다른 USB: 9.0.23 `vb_rel` 의 `1:\…` 전체 경로)
    pub vol_v: usize,
    /// 최근 파일 열기 (3차 A, 9.0.23 `recent_open`): `Some((경로 길이, 키))` 면 창을 그 파일의 폴더에서 열고 그 파일에 대고 키(Enter·B·T)를 누른 것처럼 한다.
    /// 경로는 `path_auto`. 파일을 못 찾으면 고르지 않고 끝내고 `auto_missing` 을 켠다
    pub auto: Option<(usize, u8)>,
    pub path_auto: [u8; io_svc::PATH_MAX],
    pub auto_missing: bool,
    /// 묶음(zip·7z·lzh…) 안에서 고른 하드디스크 이미지: (경로 길이 = `path_h` 앞의 묶음 경로, 풀어 둔 메모리). 바뀐 내용은 저장 안 함 (9.0.23 `hz_open`, `crate::arcio`)
    pub hard_mem: Option<(usize, &'static mut [u8])>,
    /// 탐색기에서 고른 롬이 DB 에 없으면 종류를 묻는다 (9.0.23 `cart_ask_ok`: 최근 파일·상태 복원에서는 묻지 않음 — 그건 `auto` 가 알림). 카트리지를 꽂을 때만 켬
    pub ask: bool,
    /// 묻느라 읽은 롬 DB (부르는 쪽이 이어서 씀 — 다시 읽지 않게). 묻고 기억했으면 사용자 DB 조각이 새 글
    pub dbs: Option<crate::cartio::LoadedDbs>,
    /// MIDI 파일 고르기 창(`Kind::Mid`): 부르는 쪽이 빌려 주는 연주 목록(왼쪽 칸 — 닫을 때 돌려줌), 연주 중인 곡,
    /// 왼쪽에서 Enter 로 고른 곡 (그 곡부터 연주)
    pub mid_list: Option<shell::midilist::Playlist>,
    pub mid_playing: Option<usize>,
    pub mid_start: Option<usize>,
}

impl Default for Extra {
    fn default() -> Self {
        Self {
            cancelled: false,
            hot: PickHot::default(),
            kind: Kind::Any,
            disk_b: None,
            path_b: [0; io_svc::PATH_MAX],
            hard: None,
            path_h: [0; io_svc::PATH_MAX],
            tape: None,
            path_t: [0; io_svc::PATH_MAX],
            vhd: None,
            path_v: [0; io_svc::PATH_MAX],
            cfg_v: [0; 128],
            cfg_len: 0,
            vhd_slot: None,
            vhd_del: false,
            vhd_raise: None,
            vhd_open: None,
            vol_v: 0,
            auto: None,
            path_auto: [0; io_svc::PATH_MAX],
            auto_missing: false,
            hard_mem: None,
            ask: false,
            dbs: None,
            mid_list: None,
            mid_playing: None,
            mid_start: None,
        }
    }
}

/// 읽어 둔 디스크 이미지 하나(드라이브 B 용)
pub struct DiskImg {
    pub path_len: usize,
    pub size: usize,
    pub buf: &'static mut [u8],
}

/// 카세트 테이프 파일 크기 한도 (디스크 이미지는 9.0.23 처럼 [`menu::disk_file_fits`] — 1.44 MB·512 배수)
const TAPE_FILE_MAX: usize = 4 << 20;
/// 테이프에 녹음할 수 있는 여유(바이트)
const TAPE_SPARE: usize = 64 << 10;

/// 롬 종류 풀다운 (9.0.23 `rt_dd_open_for`): 열려 있는 동안 기계는 계속 돈다(`tick`). 고르면 `Some(종류)`, Esc 면 `None`. `ask` = DB 에 없는 롬을 꽂으며 묻는 중 (안내 글).
/// `under` = 밑의 고르기 창 그리기 (MSX 화면이 바뀌면 그 위에 창과 풀다운을 함께 다시 그림), `anchor` = 펼칠 자리
#[allow(clippy::too_many_arguments)]
fn type_dialog(
    t: &BspToken,
    ui: &mut Ui<'_>,
    st: &mut dyn Vol,
    prev: &mut [u8; 8],
    hot: &mut PickHot,
    tick: &mut Option<Tick<'_>>,
    cur: msx_core::cart::Mapper,
    ask: bool,
    anchor: (u32, u32, u32),
    under: &dyn Fn(&mut Canvas<'_>, &dyn Vol),
) -> Option<msx_core::cart::Mapper> {
    let mut w = shell::typepick::TypePick::new(cur, ask);
    let mut redraw = true;
    let out = loop {
        if redraw {
            redraw = false;
            let sc = ui.scale();
            let all = (0, 0, ui.mn.w, ui.mn.h);
            let vol: &dyn Vol = &*st;
            ui.paint(t, |c| {
                under(c, vol);
                w.draw(c, &font::SMALL, sc, Some(anchor));
                all
            });
        }
        match next_key(st, prev, hot) {
            0 if hot.act.is_some() => break None, // 단축키: 창을 닫는다
            0 => match tick.as_deref_mut() {
                Some(f) => {
                    if f(st, &mut *ui.back).is_some() {
                        redraw = true;
                    }
                }
                None => core::hint::spin_loop(),
            },
            k => {
                ui.restore_behind();
                match w.key(k) {
                    shell::typepick::Event::Chosen(m) => break Some(m),
                    shell::typepick::Event::Cancel => break None,
                    shell::typepick::Event::None => redraw = true,
                }
            }
        }
    };
    ui.restore_behind();
    out
}

/// 사용자 DB(`Databases/x86msx_user_roms.txt`)에 고른 종류를 기억한다 (9.0.23 `usrdb_add`): 같은 SHA-1 줄은 빼고 끝에 더해 쓰고, 읽어 둔 DB 도 새 글로 바꾼다
#[allow(clippy::too_many_arguments)]
fn usr_remember(
    t: &BspToken,
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    ex: &mut Extra,
    hex: &msx_core::romdb::Hex,
    m: msx_core::cart::Mapper,
    name: &str,
) {
    const USR_PATH: &str = "Databases/x86msx_user_roms.txt";
    let mut dbs = ex.dbs.unwrap_or_default();
    let mut out = [0u8; shell::cartdb::USRDB_MAX];
    let n = shell::cartdb::usr_add(dbs.usr, hex, m, name, &mut out);
    let _ = save_small(st, tsc_hz, scratch, USR_PATH, &out[..n]);
    if let Some(buf) = hal::uefi::alloc_pages(t, shell::cartdb::USRDB_MAX, false) {
        buf[..n].copy_from_slice(&out[..n]);
        let b: &'static [u8] = buf;
        dbs.usr = &b[..n];
    }
    ex.dbs = Some(dbs);
}

/// 가상 하드 폴더 창의 상태 (9.0.23 `vb_ask`·`vb_form`) — 창은 한 번에 하나라 크기 차이는 상관없음
#[allow(clippy::large_enum_variant)]
enum Vb {
    None,
    /// "하드 폴더로 만들까요?" — 고른 폴더 경로
    Ask(
        shell::vhdform::Ask,
        shell::toolwin::Txt<{ io_svc::PATH_MAX }>,
    ),
    /// 새로 만들기·설정 — 기존 폴더의 경로 (새로 만들 땐 비어 있음)
    Form(
        shell::vhdform::Form,
        shell::toolwin::Txt<{ io_svc::PATH_MAX }>,
    ),
}

/// 설정 창을 연다 (`shell::vhdform::open_form` — 폴더 안 파일 크기·루트의 DOS 파일을 읽어 채움). `is_new` 면 `path` = 지금 폴더(안에 새로 만듦), 아니면 `path` = 고른 폴더
#[allow(clippy::too_many_arguments)]
fn vb_form(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    is_new: bool,
    path: &str,
    mb: u32,
    kind: i32,
    drive: u8,
) -> shell::vhdform::Form {
    let mut ej = 0u32;
    let mut h = crate::toolhost::VolHost::new(st, tsc_hz, scratch, false, &mut ej);
    shell::vhdform::open_form(&mut h, is_new, path, mb, kind, drive)
}

/// 설정 창의 [저장] (`shell::vhdform::save`): 폴더(새로 만들 때)와 설정 파일 `X86MSX.VHD` 를 쓰고, 고른 것으로 돌려줄 값(`ex`)을 채운다.
/// 못 하면 이유를 창에 남기고 `false` (창은 그대로)
#[allow(clippy::too_many_arguments)]
fn vb_save(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    f: &mut shell::vhdform::Form,
    cur_dir: &str,
    folder: &str,
    l: &Listing,
    ex: &mut Extra,
) -> bool {
    let mut ej = 0u32;
    let mut h = crate::toolhost::VolHost::new(st, tsc_hz, scratch, false, &mut ej);
    let Some(sv) = shell::vhdform::save(&mut h, f, cur_dir, folder, l) else {
        return false;
    };
    let cfg = sv.cfg.as_str().as_bytes();
    ex.path_v[..cfg.len()].copy_from_slice(cfg);
    ex.vhd = Some(cfg.len());
    ex.vol_v = sv.vol;
    ex.cfg_v = [0; 128];
    ex.cfg_v[..sv.body_len].copy_from_slice(&sv.body[..sv.body_len]);
    ex.cfg_len = sv.body_len;
    ex.vhd_raise = sv.raise;
    true
}

/// 목록이 온 뒤에 할 일
enum Land {
    /// 그 이름의 줄을 고름 (없으면 맨 위), 창 맨 윗줄
    Name(Txt<{ io_svc::NAME_BYTES }>, usize),
    /// 줄 번호와 창 맨 윗줄
    At(usize, usize),
    /// 최근 파일: 그 이름의 줄에 대고 키. 없으면 창을 닫음
    Auto(Txt<{ io_svc::NAME_BYTES }>, u8),
}

/// 목록을 못 읽었을 때 할 일
#[allow(clippy::large_enum_variant)] // 창 하나에 하나뿐이고 힙이 없다
enum Miss {
    /// 있던 폴더로 되돌아감 (경로, 줄, 맨 윗줄) — 들어가지 않은 것과 같게
    Back(Txt<{ io_svc::PATH_MAX }>, usize, usize),
    /// 창의 처음 폴더로
    Home,
    /// 처음 폴더를 만들고 한 번 더
    Make,
    /// "읽을 수 없음"
    Error,
    /// 최근 파일: 창을 닫음
    Close,
}

/// 오는 중인 목록
struct Pend {
    load: Load,
    land: Land,
    miss: Miss,
    /// 받는 동안 우리가 둔 줄. 줄이 이와 다르면 사람이 옮긴 것 (`moved`) — 다 받은 뒤에도 그 항목에 둔다
    sel: usize,
    moved: bool,
    /// 부탁한 시각, 첫 조각이 보였는가 (시험판 기록)
    from: u64,
    shown: bool,
}

/// 가상 하드로 잡힌 폴더(하드 폴더)인가: 설정 파일 `X86MSX.VHD` 가 들었음. 이런 폴더는 안으로 들어가지 않는다
fn hard_folder(st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], dir: &str, pmax: usize) -> bool {
    let mut b = [0u8; io_svc::PATH_MAX];
    menu::join_max(dir, msx_core::vhd::VHD_CFG, &mut b, pmax).is_some_and(|n| {
        st.size(tsc_hz, core::str::from_utf8(&b[..n]).unwrap_or(""), scratch)
            .is_some()
    })
}

/// 폴더 `dir` 로 간다. **기다리지 않는다**: 적어 둔 목록이 있으면 바로 채우고, 없으면 빈 창을 먼저 보이고 [`Win::pend`] 로 받는다
fn open_dir(
    st: &mut dyn Vol,
    cache: &mut Cache,
    kind: Kind,
    dir: &str,
    w: &mut Win,
    land: Land,
    miss: Miss,
) {
    let dir: Txt<{ io_svc::PATH_MAX }> = Txt::from(dir);
    (w.dir, w.pend, w.error) = (dir, None, false);
    if picklist::cached(st, cache, dir.as_str(), &mut w.l) {
        w.land(st, kind, land);
        crate::bootlog::diag_note(format_args!(
            "picker: folder \"{}\" drive {} from cache, listed {} shown {}",
            dir.as_str(),
            st.vol_cur(),
            w.l.len(),
            w.rows.entries()
        ));
        return;
    }
    w.l.clear();
    w.build(st, kind);
    (w.sel, w.top) = (0, 0);
    w.pend = Some(Pend {
        load: Load::new(st.vol_cur(), dir.as_str()),
        land,
        miss,
        sel: 0,
        moved: false,
        from: hal::time::tsc(),
        shown: false,
    });
}

/// 고르기 창의 지금 자리
struct Win {
    l: Listing,
    rows: Rows,
    dir: Txt<{ io_svc::PATH_MAX }>,
    sel: usize,
    top: usize,
    /// 드라이브 목록을 보는 중
    in_vols: bool,
    /// 폴더를 읽지 못함
    error: bool,
    /// 묶음(zip·7z·lzh…) 안을 보는 중 (9.0.23 `zin`)
    av: Option<crate::arcio::View>,
    /// 이 폴더의 목록이 아직 오는 중
    pend: Option<Pend>,
    /// 최근 파일의 줄을 찾음: 이 키를 누를 차례
    auto_key: u8,
    /// 최근 파일이 없어 창을 닫아야 함
    gone: bool,
}

impl Win {
    /// 고른 줄의 `Listing` 항목 번호 (`..` 이면 `None`)
    fn item(&self) -> Option<usize> {
        self.rows.item(self.sel)
    }

    /// 지금 폴더의 목록으로 줄을 만든다 (`..` = 창의 맨 위가 아니거나 USB 가 둘 이상)
    fn build(&mut self, st: &dyn Vol, kind: Kind) {
        let up = drive_count(st, kind) > 1
            || !self
                .dir
                .as_str()
                .eq_ignore_ascii_case(st.drive_root(kind, st.vol_cur()));
        self.rows.build(&self.l, kind, up, false);
    }

    /// 목록이 더 왔다: 줄을 다시 만들고, 고르던 항목 `keep` 은 화면의 같은 높이에 그대로 둔다
    fn regrow(&mut self, st: &dyn Vol, kind: Kind, keep: Option<usize>) {
        let down = self.sel.saturating_sub(self.top);
        self.build(st, kind);
        if let Some(r) =
            keep.and_then(|i| (0..self.rows.len()).find(|&r| self.rows.item(r) == Some(i)))
        {
            (self.sel, self.top) = (r, r.saturating_sub(down));
        }
    }

    /// 목록이 다 왔다
    fn land(&mut self, st: &dyn Vol, kind: Kind, land: Land) {
        self.build(st, kind);
        match land {
            Land::Name(name, top) => {
                (self.sel, self.top) = (self.rows.find(&self.l, name.as_str()).unwrap_or(0), top)
            }
            Land::At(sel, top) => {
                (self.sel, self.top) = (sel.min(self.rows.len().saturating_sub(1)), top)
            }
            Land::Auto(name, key) => match self.rows.find(&self.l, name.as_str()) {
                Some(r) => (self.sel, self.auto_key) = (r, key),
                None => self.gone = true,
            },
        }
    }

    /// 목록을 못 읽었다
    fn missed(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        cache: &mut Cache,
        kind: Kind,
        miss: Miss,
    ) {
        let home = st.drive_root(kind, st.vol_cur());
        let top = || Land::At(0, 0);
        match miss {
            Miss::Back(dir, sel, at) => open_dir(
                st,
                cache,
                kind,
                dir.as_str(),
                self,
                Land::At(sel, at),
                Miss::Error,
            ),
            Miss::Home => open_dir(st, cache, kind, home, self, top(), Miss::Make),
            Miss::Make if st.vol_cur() == 0 && !home.is_empty() => {
                make_dirs(st, tsc_hz, scratch, home);
                open_dir(st, cache, kind, home, self, top(), Miss::Error);
            }
            Miss::Make | Miss::Error => {
                self.error = true;
                self.l.clear();
                self.rows.build(&self.l, kind, true, true);
                (self.sel, self.top) = (0, 0);
            }
            Miss::Close => self.gone = true,
        }
    }

    /// 드라이브를 골랐다: 부팅 USB = 이 창의 처음 폴더, 다른 USB = 맨 위
    fn pick_drive(&mut self, st: &mut dyn Vol, cache: &mut Cache, kind: Kind, vol: usize) {
        st.vol_select(vol);
        (self.in_vols, self.av) = (false, None);
        let home = st.drive_root(kind, st.vol_cur());
        open_dir(st, cache, kind, home, self, Land::At(0, 0), Miss::Error);
    }

    /// 위로 (9.0.23 `go_up`·`zin_leave`): 묶음 안이면 묶음 줄로, 창의 맨 위면 (USB 가 둘 이상일 때) 드라이브 목록으로
    fn go_up(&mut self, st: &mut dyn Vol, cache: &mut Cache, kind: Kind) {
        if let Some(v) = self.av.take() {
            let dir = self.dir;
            open_dir(
                st,
                cache,
                kind,
                dir.as_str(),
                self,
                Land::At(v.back.0, v.back.1),
                Miss::Error,
            );
            return;
        }
        if self.in_vols {
            return;
        }
        if self
            .dir
            .as_str()
            .eq_ignore_ascii_case(st.drive_root(kind, st.vol_cur()))
        {
            let n = drive_count(st, kind);
            if n > 1 {
                (self.in_vols, self.pend, self.error) = (true, None, false);
                self.l.set_dirs((0..n).map(|i| st.vol_name(i)));
                self.rows.build(&self.l, kind, false, true);
                (self.sel, self.top) = (st.vol_cur().min(self.rows.len().saturating_sub(1)), 0);
            }
            return;
        }
        let from: Txt<{ io_svc::NAME_BYTES }> =
            Txt::from(self.dir.as_str().rsplit('/').next().unwrap_or(""));
        let back = Miss::Back(self.dir, self.sel, self.top);
        let up: Txt<{ io_svc::PATH_MAX }> = Txt::from(menu::parent_dir(self.dir.as_str()));
        open_dir(
            st,
            cache,
            kind,
            up.as_str(),
            self,
            Land::Name(from, 0),
            back,
        );
    }
}

/// 처음 폴더를 만들 때의 꼬리표: 답을 기다리지 않는다 (완료는 버려짐)
const MKDIR_TAG: u32 = 0xC000_0749;

/// 처음 폴더(`Storage Device/…`)를 만든다 (9.0.23 `P.create`). 넘겨받은 USB 는 부탁만 한다 — IO 코어가 차례대로 하므로 뒤에 거는 목록보다 먼저 만들어진다
fn make_dirs(st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], dir: &str) {
    for end in dir
        .match_indices('/')
        .map(|(i, _)| i)
        .chain(core::iter::once(dir.len()))
    {
        match st.storage() {
            Some(u) => {
                io_boot::allow_writes();
                let _ = u.client().mkdir(MKDIR_TAG, &dir[..end]);
            }
            None => {
                let _ = st.mkdir(tsc_hz, &dir[..end], scratch);
            }
        }
    }
}

/// 정보 칸에 보일 파일 `(폴더, 이름, 크기)` — 폴더·`..`·묶음 안은 없음
fn picked_file(w: &Win) -> Option<(&str, &str, u64)> {
    let i = w.item().filter(|_| w.av.is_none() && !w.in_vols)?;
    let it = w.l.item(i);
    (!it.dir).then(|| (w.dir.as_str(), w.l.name(i), it.size))
}

/// 고르기 창 한 장 (창 + 열린 풀다운·묻기 창·알림·포인터). 롬 종류 풀다운도 밑그림으로 이것을 다시 그린다.
#[allow(clippy::too_many_arguments)]
/// MIDI 파일 고르기의 두 칸 상태 (마스터님 2026-12-12): 왼쪽 연주 목록, 키가 왼쪽에 있나, 오른쪽에서 Space 로 표시한 줄(목록 번호)과 그 폴더
struct MidPick {
    list: shell::midilist::Playlist,
    left: bool,
    marks: [u16; shell::midilist::LIST_MAX],
    nm: usize,
    dir: u64,
    playing: Option<usize>,
}

impl MidPick {
    fn marked(&self, i: usize) -> bool {
        self.marks[..self.nm].contains(&(i as u16))
    }

    /// 표시 켜기·끄기 (한도까지)
    fn toggle(&mut self, i: usize) {
        if let Some(k) = self.marks[..self.nm].iter().position(|&m| usize::from(m) == i) {
            self.marks.copy_within(k + 1..self.nm, k);
            self.nm -= 1;
        } else if self.nm < self.marks.len() {
            self.marks[self.nm] = i as u16;
            self.nm += 1;
        }
    }
}

/// 폴더 경로의 지문 (폴더가 바뀌면 표시를 지우려고)
fn dir_sig(s: &str) -> u64 {
    s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3))
}

/// 오른쪽에서 표시한 곡들(없으면 지금 줄 하나)을 읽어 연주 목록 끝에 넣는다 — 이 창의 읽기는 기다리는 동안에도 MSX 가 돈다. 돌려줌 = (넣은 수, 못 넣은 수)
fn mid_add(st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], pmax: usize, w: &Win, m: &mut MidPick, cur: Option<usize>) -> (usize, usize) {
    let mut idx = [0usize; shell::midilist::LIST_MAX];
    let n = if m.nm > 0 {
        let mut k = m.nm;
        for (d, &v) in idx.iter_mut().zip(&m.marks[..m.nm]) {
            *d = usize::from(v);
        }
        idx[..k].sort_unstable(); // 목록 차례대로
        k = k.min(idx.len());
        k
    } else if let Some(i) = cur.filter(|&i| i < w.l.len() && !w.l.item(i).dir) {
        idx[0] = i;
        1
    } else {
        0
    };
    let (mut ok, mut bad) = (0, 0);
    for &i in &idx[..n] {
        let (name, size) = (w.l.name(i), w.l.item(i).size as usize);
        let mut full = [0u8; io_svc::PATH_MAX];
        let added = menu::join_max(w.dir.as_str(), name, &mut full, pmax).is_some_and(|pl| {
            let p = core::str::from_utf8(&full[..pl]).unwrap_or("");
            m.list.add(name, size, |b| read_file(st, tsc_hz, p, size, scratch, b))
        });
        if added { ok += 1 } else { bad += 1 }
    }
    m.nm = 0;
    (ok, bad)
}

#[allow(clippy::too_many_arguments)]
fn paint_picker(
    cv: &mut Canvas<'_>,
    st: &dyn Vol,
    sc: u32,
    w: &Win,
    ut: &shell::typepick::UserTypes,
    kind: Kind,
    dd: Option<usize>,
    vb: &Vb,
    note: &str,
    pt: Option<(i32, i32)>,
    behind: Option<Behind<'_>>,
    found: &TypeScan,
    mid: Option<&MidPick>,
    info: &mut crate::infopane::InfoPane,
) -> (browse::Geo, DriveDd) {
    if let Some(b) = behind {
        b.borrow_mut().draw(cv);
    }
    let mut drive: Txt<96> = Txt::new();
    let mut path: Txt<200> = Txt::new();
    if w.in_vols {
        drive.push(tr(S::Drives));
    } else {
        browse::drive_name(st.vol_cur(), st.vol_name(st.vol_cur()), &mut drive);
        let inside =
            w.av.as_ref()
                .map(|v| v.path().rsplit('/').next().unwrap_or(""));
        for part in w
            .dir
            .as_str()
            .split('/')
            .chain(inside)
            .filter(|s| !s.is_empty() && *s != io_boot::DRIVE2)
        {
            if !path.is_empty() {
                path.push(" > ");
            }
            path.push(part);
        }
    }
    // 이 폴더에서 종류를 직접 고른 롬은 `종류*` (9.0.23 `x->user_type` 표시)
    let mut ov_idx = [usize::MAX; shell::typepick::UserTypes::N];
    let mut ov_txt: [Line; shell::typepick::UserTypes::N] = core::array::from_fn(|_| Line::new());
    if w.av.is_none() && !w.in_vols {
        let mut k = 0;
        let l = &w.l;
        ut.in_dir(w.dir.as_str(), |name, m| {
            if let Some(i) = (0..l.len()).find(|&i| !l.item(i).dir && l.name(i) == name)
                && k < ov_idx.len()
            {
                ov_idx[k] = i;
                ov_txt[k].push(shell::typepick::label(m)).push("*");
                k += 1;
            }
        });
    }
    let cell = |r: usize| match w.rows.item(r) {
        None => browse::Cell {
            name: "..",
            dir: true,
            size: 0,
            kind: "",
            sys: "",
            cap: "",
        },
        Some(i) => {
            let (nm, it) = (w.l.name(i), w.l.item(i));
            let k = match ov_idx.iter().position(|&x| x == i) {
                _ if mid.is_some_and(|m| m.marked(i)) => shell::browse_ui::MID_MARK,
                Some(k) => ov_txt[k].as_str(),
                None => found
                    .label(i)
                    .unwrap_or_else(|| kind_label(kind, nm, it.size)),
            };
            let c = vhd_cell_of(
                matches!(kind, Kind::Vhd(_)),
                found,
                i,
                nm,
                it.dir,
                it.size,
                k,
            );
            match mid {
                Some(m) => mid_cell(c, found, i, m.marked(i)),
                None => c,
            }
        }
    };
    // 아래 "파일 이름" 칸: 고른 파일 (가상 하드 창은 고른 폴더)
    let folders = matches!(kind, Kind::Vhd(_));
    let cur_name = w
        .item()
        .filter(|&i| w.l.item(i).dir == folders)
        .map_or("", |i| w.l.name(i));
    let side = info.side(kind, w.in_vols);
    if side == Some(true) {
        info.select(picked_file(w));
    }
    let view = browse::View {
        kind,
        drive: drive.as_str(),
        path: path.as_str(),
        rows: w.rows.len(),
        count: w.rows.entries(),
        sel: w.sel,
        top: w.top,
        in_arc: w.av.is_some(),
        error: w.error,
        name: cur_name,
        cascade: behind.is_some(),
        loading: w.pend.is_some(),
        dim: mid.is_some_and(|m| m.left), // 연주 목록에 초점이 가면 이쪽 노란 줄은 끔 (마스터님 2026-12-13)
        side,
    };
    let geo = browse::draw(cv, &font::SMALL, sc, &view, &cell);
    info.draw(cv, geo.side);
    if let Some(m) = mid {
        let win = shell::browse_ui::mid_win(cv.w, cv.h);
        shell::midilist::draw(cv, &m.list, win, m.left, m.playing);
    }
    let mut dd_geo = DriveDd::default();
    if let Some(d) = dd {
        let (n, cur) = (drive_count(st, kind), st.vol_cur());
        let vols: &dyn Vol = st;
        let name = |i: usize| {
            Some(vols.vol_name(i))
                .filter(|s| !s.is_empty())
                .unwrap_or("Drive 1 (boot)")
        }; // 넘겨받은 USB 는 볼륨 이름이 없음
        dd_geo = DriveDd::draw(cv, &font::SMALL, sc, geo.chip, n, &name, d, cur);
    }
    match vb {
        Vb::None => {}
        Vb::Ask(a, p) => {
            a.draw(
                cv,
                &font::SMALL,
                sc,
                p.as_str().rsplit('/').next().unwrap_or(""),
            );
        }
        Vb::Form(f, _) => {
            f.draw(cv, &font::SMALL, sc);
        }
    }
    if !note.is_empty() {
        shell::ui::Ui::new(&font::SMALL, sc).toast(cv, note, 1000);
    }
    if let Some((px, py)) = pt {
        shell::menubar::draw_pointer(cv, px as u32, py as u32, sc);
    }
    (geo, dd_geo)
}

/// ROMtype 칸 때문에 풀어 보는 묶음의 최대 크기 (일꾼의 묶음 자리 크기). 더 큰 것은 건너뜀
const SCAN_ARC_MAX: u64 = 1 << 20;

/// 목록의 ROMtype 칸을 채우는 일: 파일을 [`CH`] 조각씩 읽어 서명·크기로 추정 (9.0.23 `probe_type`). 묶음(zip …)은 [`SCAN_ARC_MAX`] 까지 안의 롬을 풀어 봄.
/// 알아낸 것은 [`shell::typecache`] 에 적어 두어 다음에는 읽지 않는다
struct TypeScan {
    /// 어느 폴더의 것인가 (볼륨, 경로)
    vol: usize,
    dir: Txt<{ io_svc::PATH_MAX }>,
    /// 최근에 알아낸 것 (항목, 있음, 글) — 차면 오래된 것부터 덮음. 글이 비면 "알 수 없음"(다시 읽지 않음)
    kinds: [(usize, bool, Txt<24>); 256],
    next: usize,
    /// 읽는 중: (항목, 읽은 바이트)
    at: Option<(usize, usize)>,
    /// zip 끝부분만 먼저 본 항목
    peeked: Option<usize>,
    /// 걸어 두고 아직 못 받은 읽기: (번호표, 파일 자리) — 넘겨받은 USB
    req: Option<(u32, u64)>,
    /// 폴더가 바뀔 때마다 하나씩 는다 (일꾼에게 맡긴 것이 옛 폴더의 것인지 가린다)
    turn: u32,
    /// 일꾼 코어에 맡겨 둔 풀기·추정 ([`TYPE_TASK`])
    job: Option<TypeJob>,
    /// 지난번 그린 뒤 이름표가 새로 붙은 항목 (그 줄만 다시 그리게). `fresh_n` 이 칸 수보다 크면 넘침 = 창 전체를 다시
    fresh: [usize; 32],
    fresh_n: usize,
    /// 가상 하드 창: 줄마다 알아낸 것 (차면 오래된 것부터 덮음), 지금까지 넣은 수
    vinfo: [VhdInfo; VHD_INFO_N],
    vn: usize,
}

/// 일꾼에게 맡긴 판별 하나: 끝나면 이 정보로 이름표를 붙인다
#[derive(Clone, Copy)]
struct TypeJob {
    /// 맡길 때의 [`TypeScan::turn`] 과 항목 번호
    turn: u32,
    item: usize,
    /// 기록 파일의 열쇠와 파일 크기
    key: u64,
    size: u64,
    path: Txt<{ io_svc::PATH_MAX }>,
    /// 맡긴 시각 (TSC)
    at: u64,
}

/// 일꾼에게 주는 것: 읽어 둔 파일이 묶음인가, 그 크기
struct TypeIn {
    zip: bool,
    size: usize,
}

/// 일꾼이 쓰는 자리와 결과. 자리는 처음 쓸 때 한 번 잡아 계속 쓴다 (탐색기의 다른 버퍼와 겹치지 않게 따로)
struct TypeOut {
    bufs: Option<TypeBufs>,
    /// (롬 크기, 추정) — 못 풀었으면 `None`
    got: Option<(usize, msx_core::cart::Guess)>,
}

/// 그릴 칸 하나: 가상 하드 창의 하드 폴더는 종류 글이 [`shell::browse_ui::VHD_MARK`] (보라색) + SYSTEM·용량 칸
fn vhd_cell_of<'a>(
    vhd: bool,
    found: &'a TypeScan,
    i: usize,
    name: &'a str,
    dir: bool,
    size: u64,
    kind: &'a str,
) -> browse::Cell<'a> {
    if !vhd || !dir {
        return browse::Cell {
            name,
            dir,
            size,
            kind,
            sys: "",
            cap: "",
        };
    }
    let (hard, sys, cap) = found.vhd_cell(i);
    browse::Cell {
        name,
        dir,
        size,
        kind: if hard {
            shell::browse_ui::VHD_MARK
        } else {
            kind
        },
        sys,
        cap,
    }
}

/// MIDI 파일 고르기 칸: 표시한 줄은 [`shell::browse_ui::MID_MARK`], 곡 종류는 `sys` 칸 (모르면 빈 글 — 알아내면 그 줄만 다시 그림)
fn mid_cell<'a>(mut c: browse::Cell<'a>, found: &'a TypeScan, i: usize, marked: bool) -> browse::Cell<'a> {
    if !c.dir {
        c.kind = if marked { shell::browse_ui::MID_MARK } else { "" };
        c.sys = found.label(i).unwrap_or("");
    }
    c
}

/// 가상 하드 창 줄 하나에서 알아낸 것
#[derive(Clone, Copy)]
struct VhdInfo {
    item: usize,
    /// 다음에 물을 걸음: 0 표식 · 1 NEXTOR.SYS · 2 MSXDOS2.SYS · 3 MSXDOS.SYS, 4 = 다 앎
    stage: u8,
    /// `X86MSX.VHD` 가 있는 하드 폴더인가
    hard: bool,
    /// SYSTEM 칸: 먼저 찾은 DOS 시스템 파일 이름, 없으면 "-"
    sys: &'static str,
    /// 용량 칸 ("32 MB"), 하드 폴더만
    cap: Txt<12>,
}

/// SYSTEM 칸에 보일 DOS 시스템 파일 (찾는 차례)
const VHD_SYS: [&str; 3] = ["NEXTOR.SYS", "MSXDOS2.SYS", "MSXDOS.SYS"];
const VHD_INFO_N: usize = 48;

struct TypeBufs {
    /// 읽어 둔 묶음 ([`SCAN_ARC_MAX`] 바이트)
    zin: &'static mut [u8],
    /// 롬 (묶음이면 푼 것, 아니면 읽은 그대로)
    rom: &'static mut [u8],
    w: msx_core::arcx::Work<'static>,
}

/// ROMtype 판별의 무거운 부분(묶음 풀기 + 매퍼 추정)을 일꾼 코어에서 한다 — 본체 코어(MSX·소리)가 그동안 멈추지 않게.
/// 일꾼이 없는 PC 에서는 본체가 바로 한다(결과는 같다).
static TYPE_TASK: rt_sched::Task<TypeIn, TypeOut> = rt_sched::Task::new(
    type_job,
    TypeIn {
        zip: false,
        size: 0,
    },
    TypeOut {
        bufs: None,
        got: None,
    },
);

/// [`TYPE_TASK`] 의 일: 묶음이면 넣을 때와 같은 롬([`crate::cartio::rom_from_arc`] 와 같은 순서)을 풀고, 그 롬으로 추정한다.
fn type_job(i: &TypeIn, o: &mut TypeOut) {
    use msx_core::arcx;
    o.got = None;
    let Some(b) = o.bufs.as_mut() else { return };
    let len = if i.zip {
        let Some(zin) = b.zin.get(..i.size) else {
            return;
        };
        let mut name = [0u8; 64];
        let r = match arcx::extract_nth(zin, menu::ARC_ROM, 0, b.rom, &mut name, &mut b.w)
            .map(|r| r.0)
        {
            Err(msx_core::zipx::ZipError::None) => {
                arcx::extract(zin, "", b.rom, &mut name, &mut b.w).map(|r| r.0)
            }
            r => r,
        };
        r.ok().filter(|&n| n > 0)
    } else {
        Some(i.size)
    };
    o.got = len.and_then(|n| b.rom.get(..n).map(|d| (n, msx_core::cart::guess(d))));
}

/// 일꾼의 자리를 (없으면) 잡는다. 못 잡으면 `false`
fn type_bufs_ready(t: &BspToken, rom_cap: usize) -> bool {
    use msx_core::arcx::Work;
    TYPE_TASK
        .with_io(|_, o| {
            if o.bufs.is_none() {
                let (Some(zin), Some(rom), Some(bytes), Some(words)) = (
                    hal::uefi::alloc_pages(t, SCAN_ARC_MAX as usize, false),
                    hal::uefi::alloc_pages(t, rom_cap, false),
                    hal::uefi::alloc_pages(t, Work::BYTES, false),
                    hal::uefi::alloc_u32(t, Work::WORDS, false),
                ) else {
                    return false;
                };
                let Some(w) = Work::new(bytes, words) else {
                    return false;
                };
                o.bufs = Some(TypeBufs { zin, rom, w });
            }
            true
        })
        .unwrap_or(false)
}

/// zip 의 목록만 볼 때 읽는 끝부분 크기
const ZIP_TAIL: usize = 4096;

impl TypeScan {
    fn new() -> Self {
        Self {
            vol: 0,
            dir: Txt::new(),
            kinds: [(0, false, Txt::new()); 256],
            next: 0,
            at: None,
            peeked: None,
            req: None,
            turn: 0,
            job: None,
            fresh: [0; 32],
            fresh_n: 0,
            vinfo: [VhdInfo {
                item: 0,
                stage: 0,
                hard: false,
                sys: "",
                cap: Txt::new(),
            }; VHD_INFO_N],
            vn: 0,
        }
    }

    fn label(&self, i: usize) -> Option<&str> {
        self.kinds
            .iter()
            .find(|k| k.1 && k.0 == i)
            .map(|k| k.2.as_str())
    }

    fn put(&mut self, i: usize, label: &str) {
        self.kinds[self.next] = (i, true, Txt::from(label));
        self.next = (self.next + 1) % self.kinds.len();
        if let Some(f) = self.fresh.get_mut(self.fresh_n) {
            *f = i;
        }
        self.fresh_n += 1;
    }

    /// 가상 하드 창 줄 `i` 의 알아낸 것의 자리 (없으면 `None`)
    fn vinfo_slot(&self, i: usize) -> Option<usize> {
        self.vinfo[..self.vn.min(VHD_INFO_N)]
            .iter()
            .position(|v| v.item == i)
    }

    /// 가상 하드 창 줄 `i` 의 알아낸 것: (하드 폴더인가, SYSTEM 칸 글, 용량 글). 모르는 칸은 빈 글
    fn vhd_cell(&self, i: usize) -> (bool, &str, &str) {
        self.vinfo_slot(i).map_or((false, "", ""), |s| {
            let v = &self.vinfo[s];
            (
                v.hard,
                if v.stage >= 4 { v.sys } else { "" },
                v.cap.as_str(),
            )
        })
    }

    /// 마운트 해제 (표식 파일을 지움) 뒤: 그 줄은 이제 하드 폴더가 아님 (보라색 → 그냥 폴더)
    fn vhd_unmarked(&mut self, i: usize) {
        if let Some(s) = self.vinfo_slot(i) {
            self.vinfo[s].hard = false;
            self.vinfo[s].cap = Txt::new();
        }
    }

    /// 가상 하드 창: 보이는 폴더 줄 중 아직 다 모르는 하나를 한 걸음씩 알아본다 (기다리지 않음 — 넘겨받은 USB 는 걸어 두고 다음 바퀴에 받는다).
    /// 걸음: 0 표식 `X86MSX.VHD` 읽기(있으면 하드 폴더 + 용량) → 1 `NEXTOR.SYS` → 2 `MSXDOS2.SYS` → 3 `MSXDOS.SYS` 있는지 (먼저 찾은 것이 SYSTEM 칸).
    /// `true` = 새로 알아낸 것이 있어 다시 그려야 함
    #[allow(clippy::too_many_arguments)]
    fn vhd_step(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        w: &Win,
        geo: &browse::Geo,
        pmax: usize,
    ) -> bool {
        if self.vol != st.vol_cur() || self.dir.as_str() != w.dir.as_str() {
            *self = Self {
                vol: st.vol_cur(),
                dir: w.dir,
                turn: self.turn.wrapping_add(1),
                job: self.job,
                ..Self::new()
            };
        }
        let undone = |s: &Self, i: usize| s.vinfo_slot(i).is_none_or(|k| s.vinfo[k].stage < 4);
        let Some(i) = (geo.top..geo.top + geo.vis)
            .filter_map(|r| w.rows.item(r))
            .find(|&i| w.l.item(i).dir && undone(self, i))
        else {
            return false;
        };
        let slot = match self.vinfo_slot(i) {
            Some(s) => s,
            None => {
                let s = self.vn % VHD_INFO_N;
                self.vinfo[s] = VhdInfo {
                    item: i,
                    stage: 0,
                    hard: false,
                    sys: "",
                    cap: Txt::new(),
                };
                self.vn += 1;
                s
            }
        };
        let stage = self.vinfo[slot].stage;
        let file = if stage == 0 {
            msx_core::vhd::VHD_CFG
        } else {
            VHD_SYS[usize::from(stage) - 1]
        };
        let (mut a, mut b) = ([0u8; io_svc::PATH_MAX], [0u8; io_svc::PATH_MAX]);
        let path = menu::join_max(w.dir.as_str(), w.l.name(i), &mut a, pmax)
            .and_then(|n| {
                menu::join_max(
                    core::str::from_utf8(&a[..n]).unwrap_or(""),
                    file,
                    &mut b,
                    pmax,
                )
            })
            .and_then(|m| core::str::from_utf8(&b[..m]).ok());
        // 답: (있는가, 표식 글 앞부분) — `None` = 아직 (다음 바퀴)
        let mut cfg = [0u8; 128];
        let found: Option<(bool, usize)> = match path {
            None => Some((false, 0)),
            Some(path) => match st.storage() {
                None => {
                    let size = st.size(tsc_hz, path, &mut []);
                    Some(match (stage, size) {
                        (_, None) => (false, 0),
                        (0, Some(sz)) => read_cfg(st, tsc_hz, path, sz, scratch, &mut cfg)
                            .map_or((false, 0), |n| (true, n)),
                        _ => (true, 0),
                    })
                }
                Some(u) if !readable(u, path) => Some((false, 0)),
                Some(u) => {
                    let key = ((i as u64) << 8) | u64::from(stage);
                    match self.req.filter(|r| r.1 == key) {
                        // 걸어 둔 것이 없거나 다른 것: 이 걸음을 새로 건다 (옛 것은 잊힘)
                        None => {
                            let ask = if stage == 0 {
                                Ask::Read {
                                    path,
                                    off: 0,
                                    len: 128,
                                }
                            } else {
                                Ask::Size(path)
                            };
                            self.req = pickio::post(u, ask).ok().map(|t| (t, key));
                            None
                        }
                        Some((ticket, _)) => match pickio::poll(ticket, tsc_hz) {
                            Ans::Wait => None,
                            Ans::Gone
                            | Ans::Done {
                                status: io_svc::status::BUSY,
                                ..
                            } => {
                                self.req = None;
                                None
                            }
                            Ans::Done { status, value } => {
                                self.req = None;
                                if status != io_svc::status::OK {
                                    Some((false, 0))
                                } else if stage == 0 {
                                    // 표식은 127 바이트까지만 (더 크면 하드 폴더가 아님, 9.0.23 `vhd_cfg_read`)
                                    let n = (value as usize).min(cfg.len());
                                    cfg[..n].copy_from_slice(&pickio::data()[..n]);
                                    Some((n <= 127, n))
                                } else {
                                    Some((true, 0))
                                }
                            }
                        },
                    }
                }
            },
        };
        let Some((yes, n)) = found else { return false };
        let v = &mut self.vinfo[slot];
        if stage == 0 {
            v.hard = yes;
            if yes {
                let (mb, _) = msx_core::vhd::cfg_parse(&cfg[..n]);
                let _ = core::fmt::Write::write_fmt(&mut v.cap, format_args!("{mb} MB"));
            }
            v.stage = 1;
            return yes;
        }
        if yes {
            (v.sys, v.stage) = (VHD_SYS[usize::from(stage) - 1], 4);
        } else if stage == 3 {
            (v.sys, v.stage) = ("-", 4);
        } else {
            v.stage += 1;
        }
        v.stage >= 4
    }
    /// MIDI 파일 고르기: 보이는 곡 줄의 종류(GS·XG·GM … [`shell::miditype`])를 하나씩 알아낸다 (마스터님 2026-12-13).
    /// 기억(`memo`)에 있는 줄은 읽지 않고 한 번에 채우고, 없는 줄은 앞부분([`shell::miditype::HEAD`])만 IO 코어에 걸어 두고 다음 바퀴에 받는다 —
    /// 한 번에 한 파일이라 큰 폴더도 목록은 빠르고, 본체(MSX·소리)는 기다리지 않는다. `true` = 새로 알아낸 것이 있어 그 줄을 다시 그려야 함
    #[allow(clippy::too_many_arguments)]
    fn mid_step(
        &mut self,
        memo: &mut shell::miditype::Memo,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        w: &Win,
        geo: &browse::Geo,
        pmax: usize,
    ) -> bool {
        use shell::miditype::{self, MidiType};
        if self.vol != st.vol_cur() || self.dir.as_str() != w.dir.as_str() {
            *self = Self {
                vol: st.vol_cur(),
                dir: w.dir,
                turn: self.turn.wrapping_add(1),
                job: self.job,
                ..Self::new()
            };
        }
        let vol = self.vol;
        let key = |i: usize| shell::typecache::key(vol, w.dir.as_str(), w.l.name(i));
        let i = match self.at {
            Some((i, _)) => i,
            None => {
                let rows = (geo.top..geo.top + geo.vis)
                    .filter_map(|r| w.rows.item(r))
                    .filter(|&i| !w.l.item(i).dir && menu::is_midi(w.l.name(i)))
                    .map(|i| (i, key(i), w.l.item(i).size));
                let mut hits = [(0usize, MidiType::Plain); 64];
                let mut nh = 0;
                let next = miditype::plan(rows, |i| self.label(i).is_some(), memo, |i, t| {
                    if let Some(h) = hits.get_mut(nh) {
                        *h = (i, t);
                        nh += 1;
                    }
                });
                for &(i, t) in &hits[..nh] {
                    self.put(i, t.label());
                }
                if nh > 0 {
                    return true;
                }
                let Some(i) = next else { return false };
                i
            }
        };
        let size = w.l.item(i).size;
        let len = (size as usize).min(miditype::HEAD).min(scratch.len());
        let mut full = [0u8; io_svc::PATH_MAX];
        let path = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax)
            .and_then(|n| core::str::from_utf8(&full[..n]).ok());
        let got = match path {
            _ if size == 0 => Some(0),
            Some(p) => match self.read(st, tsc_hz, p, 0, len, scratch) {
                Poll::Ready(g) => g,
                Poll::Pending => {
                    self.at = Some((i, 0));
                    return false;
                }
            },
            None => None,
        };
        self.at = None;
        let Some(n) = got else {
            self.put(i, ""); // 못 읽은 것은 빈 칸 (이번 목록에서는 다시 하지 않음)
            return true;
        };
        let t = miditype::classify(w.l.name(i), &scratch[..n.min(len)]);
        memo.add(key(i), size, t);
        self.put(i, t.label());
        true
    }

    /// 새로 이름표가 붙은 항목들을 넘겨주고 비운다. `None` = 너무 많음 (창 전체를 다시 그릴 것)
    fn take_fresh(&mut self) -> Option<([usize; 32], usize)> {
        let n = core::mem::take(&mut self.fresh_n);
        (n <= self.fresh.len()).then_some((self.fresh, n))
    }

    /// 읽다 만 것은 버림 (다음에 처음부터). 키 처리로 목록이 바뀌었을 수 있으니, 일꾼에게 맡긴 것의 결과도 줄 번호로 붙이지 않고 기록에만 남긴다
    /// (다음 바퀴에 기록에서 찾아 붙는다)
    fn stop(&mut self) {
        (self.at, self.req) = (None, None);
        self.turn = self.turn.wrapping_add(1);
    }

    /// 다른 목록이 됨: 붙여 둔 이름표를 모두 버림 (일꾼에게 맡긴 것은 남겨 두고 받는다)
    fn clear(&mut self) {
        *self = Self {
            turn: self.turn.wrapping_add(1),
            job: self.job,
            ..Self::new()
        };
    }

    /// 파일 한 조각. 넘겨받은 USB 는 걸어 두고 다음 바퀴에 받는다(기다리지 않음), 펌웨어 길은 바로 읽는다
    fn read(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        path: &str,
        off: u64,
        len: usize,
        out: &mut [u8],
    ) -> Poll<Option<usize>> {
        let Some(u) = st.storage() else {
            return Poll::Ready(st.read(tsc_hz, 99, path, off, len, out));
        };
        if !readable(u, path) {
            return Poll::Ready(None);
        }
        let Some((ticket, _)) = self.req.filter(|r| r.1 == off) else {
            return match pickio::post(u, Ask::Read { path, off, len }) {
                Ok(t) => {
                    self.req = Some((t, off));
                    Poll::Pending
                }
                Err(PostError::Busy) => Poll::Pending,
                Err(PostError::TooBig) => Poll::Ready(None),
            };
        };
        let got = match pickio::poll(ticket, tsc_hz) {
            Ans::Wait => return Poll::Pending,
            Ans::Gone
            | Ans::Done {
                status: io_svc::status::BUSY,
                ..
            } => {
                self.req = None;
                return Poll::Pending;
            }
            Ans::Done {
                status: io_svc::status::OK,
                value,
            } => {
                let n = (value as usize).min(out.len()).min(len);
                out[..n].copy_from_slice(&pickio::data()[..n]);
                Some(n)
            }
            Ans::Done { status, .. } => {
                read_failed("file read", path, Some(status), true);
                None
            }
        };
        self.req = None;
        Poll::Ready(got)
    }

    /// 한 조각. `true` = 새로 알아낸 것이 있어 다시 그려야 함
    #[allow(clippy::too_many_arguments)]
    fn step(
        &mut self,
        t: &BspToken,
        types: &mut shell::typecache::Store,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        rom_cap: usize,
        w: &Win,
        geo: &browse::Geo,
        pmax: usize,
    ) -> bool {
        if self.vol != st.vol_cur() || self.dir.as_str() != w.dir.as_str() {
            *self = Self {
                vol: st.vol_cur(),
                dir: w.dir,
                turn: self.turn.wrapping_add(1),
                job: self.job,
                ..Self::new()
            };
        }
        // 일꾼에게 맡긴 것이 있으면 그것부터: 끝났으면 이름표를 붙이고, 아직이면 이번 바퀴는 쉰다 (자리가 하나라 다음 파일을 읽지 않는다)
        let t0 = hal::time::tsc();
        let polled = self.job_poll(t, types, tsc_hz);
        slow_part("collect", t0, tsc_hz);
        match polled {
            Poll::Ready(found) if found => return true,
            Poll::Ready(_) => {}
            Poll::Pending => return false,
        }
        let cap = rom_cap as u64;
        let want = |i: usize| {
            let it = w.l.item(i);
            !it.dir
                && if menu::is_zip(w.l.name(i)) {
                    it.size > 0 && it.size <= SCAN_ARC_MAX
                } else {
                    it.size > 32_768 && it.size <= cap
                }
        };
        let vol = self.vol;
        let key = |i: usize| shell::typecache::key(vol, w.dir.as_str(), w.l.name(i));
        let (i, off) = match self.at {
            Some(a) => a,
            None => {
                // 적어 둔 것은 읽지 않고 한 번에 채운다
                let (mut hit, mut first) = (false, None);
                for i in (geo.top..geo.top + geo.vis).filter_map(|r| w.rows.item(r)) {
                    if !want(i) || self.label(i).is_some() {
                        continue;
                    }
                    match types.find(key(i), w.l.item(i).size) {
                        Some(l) => {
                            self.put(i, l);
                            hit = true;
                        }
                        None => first = first.or(Some(i)),
                    }
                }
                if hit {
                    return true;
                }
                let Some(i) = first else { return false };
                (i, 0)
            }
        };
        let size = w.l.item(i).size as usize;
        let mut full = [0u8; io_svc::PATH_MAX];
        let path = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax)
            .and_then(|n| core::str::from_utf8(&full[..n]).ok());
        let zip = menu::is_zip(w.l.name(i));
        // 큰 zip 은 먼저 끝부분의 목록만: 안이 모두 32 KiB 이하면 통째로 읽지 않아도 "ROM"
        if off == 0 && zip && size > 2 * ZIP_TAIL && self.peeked != Some(i) {
            let t0 = hal::time::tsc();
            let got = match path {
                Some(p) => {
                    match self.read(st, tsc_hz, p, (size - ZIP_TAIL) as u64, ZIP_TAIL, scratch) {
                        Poll::Ready(g) => g,
                        Poll::Pending => {
                            self.at = Some((i, 0));
                            return false;
                        }
                    }
                }
                None => None,
            };
            slow_part("zip tail read", t0, tsc_hz);
            self.peeked = Some(i);
            self.at = Some((i, 0));
            if got == Some(ZIP_TAIL)
                && shell::typecache::zip_all_small(&scratch[..ZIP_TAIL], size as u64)
            {
                self.put(i, "ROM");
                types.add(key(i), size as u64, "ROM");
                self.at = None;
                return true;
            }
            return false;
        }
        let t0 = hal::time::tsc();
        let got = match path {
            Some(p) => match self.read(st, tsc_hz, p, off as u64, CH.min(size - off), scratch) {
                Poll::Ready(g) => g,
                Poll::Pending => {
                    self.at = Some((i, off));
                    return false;
                }
            },
            None => None,
        };
        slow_part("chunk read", t0, tsc_hz);
        let (Some(p), Some(n)) = (
            path,
            got.filter(|&n| n > 0 && n <= scratch.len() && off + n <= size),
        ) else {
            self.put(i, ""); // 못 읽은 것은 다시 하지 않음 (파일에는 적지 않음)
            self.at = None;
            return false;
        };
        // 읽은 조각을 일꾼의 자리에 모은다 (묶음은 묶음 자리, 날 롬은 롬 자리)
        let t0 = hal::time::tsc();
        let stored = type_bufs_ready(t, rom_cap)
            && TYPE_TASK
                .with_io(|_, o| {
                    let dst = o.bufs.as_mut().and_then(|b| {
                        if zip {
                            b.zin.get_mut(off..off + n)
                        } else {
                            b.rom.get_mut(off..off + n)
                        }
                    });
                    dst.map(|d| d.copy_from_slice(&scratch[..n])).is_some()
                })
                .unwrap_or(false);
        slow_part("store", t0, tsc_hz);
        if !stored {
            self.put(i, "");
            self.at = None;
            return false;
        }
        if off + n < size {
            self.at = Some((i, off + n));
            return false;
        }
        self.at = None;
        // 다 읽었다: 풀기와 추정은 일꾼에게 맡기고 기다리지 않는다
        let t0 = hal::time::tsc();
        let posted = TYPE_TASK
            .with_io(|inp, _| *inp = TypeIn { zip, size })
            .is_ok()
            && crate::POOL
                .post(
                    t,
                    &TYPE_TASK,
                    rt_sched::Class::Background,
                    rt_sched::DueFrame(0),
                )
                .is_ok();
        slow_part("post", t0, tsc_hz);
        if !posted {
            self.put(i, "");
            return false;
        }
        self.job = Some(TypeJob {
            turn: self.turn,
            item: i,
            key: key(i),
            size: size as u64,
            path: Txt::from(p),
            at: hal::time::tsc(),
        });
        matches!(self.job_poll(t, types, tsc_hz), Poll::Ready(true))
    }

    /// 맡긴 판별이 끝났는지 본다(기다리지 않음). `Ready(true)` = 이름표가 새로 붙어 다시 그려야 함, `Ready(false)` = 맡긴 것이 없음(또는 끝났는데 그릴 것 없음),
    /// `Pending` = 아직 하는 중. 일꾼이 없는 PC, 또는 2 초가 지나도 안 끝난 때는 본체가 대신 해서 끝낸다.
    fn job_poll(
        &mut self,
        t: &BspToken,
        types: &mut shell::typecache::Store,
        tsc_hz: u64,
    ) -> Poll<bool> {
        use msx_core::cart::Guess;
        use rt_sched::Collect;
        let late = self
            .job
            .is_none_or(|j| hal::time::tsc().wrapping_sub(j.at) > 2 * tsc_hz);
        let force = crate::POOL.workers_active() == 0 || (late && self.job.is_some());
        let got = match if force {
            crate::POOL.collect(t, &TYPE_TASK, 0)
        } else {
            crate::POOL.try_collect(t, &TYPE_TASK)
        } {
            Collect::Ready(o) => o.got,
            Collect::NotYet => return Poll::Pending,
            Collect::NotPosted => {
                self.job = None;
                return Poll::Ready(false);
            }
        };
        // 맡긴 정보가 없으면(창을 닫았다 다시 연 경우) 결과는 버린다 — 그 파일은 다음에 다시 읽는다
        let Some(j) = self.job.take() else {
            return Poll::Ready(false);
        };
        let label = match got {
            None => "",
            Some((len, _)) if len <= 32_768 => "ROM",
            Some((len, Guess::Known(m))) => {
                shell::typepick::label(msx_core::romdb::name_mapper(j.path.as_str(), len, m))
            }
            Some((_, Guess::NotYet(name))) => name,
        };
        if got.is_some() {
            types.add(j.key, j.size, label);
        }
        if j.turn != self.turn {
            return Poll::Ready(got.is_some()); // 폴더·목록이 바뀌었을 수 있다: 기록에만 남기고, 다음 바퀴가 기록에서 찾아 붙인다
        }
        self.put(j.item, label); // 못 푼 것은 빈 이름표 = 다시 하지 않음 (파일에는 적지 않음)
        Poll::Ready(true)
    }
}

/// 시험판: ROMtype 알아내기에 실제로 걸린 시간을 기록에 남긴다 — 알아낸 것 16 개마다 한 줄 (조각 수, 합친 시간, 가장 길었던 한 조각)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 시험판: ROMtype 한 조각 안에서 20 ms 넘게 걸린 부분을 기록에 남긴다 (어디서 본체가 멈췄는지)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

fn slow_part(_what: &str, _t0: u64, _tsc_hz: u64) {}

fn scan_note(_ticks: u64, _tsc_hz: u64, _found: bool) {}

/// 탐색기 목록의 `r` 번째 줄만 다시 그린다 ([`paint_picker`] 가 `geo` 대로 그려 둔 창 위에). 그린 사각형, 못 그리면 `None` (창 전체를 다시 그릴 것)
#[allow(clippy::too_many_arguments)]
fn paint_picker_row(
    cv: &mut Canvas<'_>,
    w: &Win,
    kind: Kind,
    found: &TypeScan,
    cascade: bool,
    geo: &browse::Geo,
    r: usize,
    mid: Option<&MidPick>,
    side: Option<bool>,
) -> Option<(u32, u32, u32, u32)> {
    let cell = |rr: usize| match w.rows.item(rr) {
        None => browse::Cell {
            name: "..",
            dir: true,
            size: 0,
            kind: "",
            sys: "",
            cap: "",
        },
        Some(i) => {
            let (nm, it) = (w.l.name(i), w.l.item(i));
            let c = vhd_cell_of(
                matches!(kind, Kind::Vhd(_)),
                found,
                i,
                nm,
                it.dir,
                it.size,
                found
                    .label(i)
                    .unwrap_or_else(|| kind_label(kind, nm, it.size)),
            );
            match mid {
                Some(m) => mid_cell(c, found, i, m.marked(i)),
                None => c,
            }
        }
    };
    let view = browse::View {
        kind,
        drive: "",
        path: "",
        rows: w.rows.len(),
        count: w.rows.entries(),
        sel: w.sel,
        top: w.top,
        in_arc: w.av.is_some(),
        error: w.error,
        name: "",
        cascade,
        loading: false,
        dim: mid.is_some_and(|m| m.left),
        side,
    };
    browse::draw_row(cv, &view, geo, r, &cell)
}

/// 가상 하드 창 정보판의 하드디스크 그림만 다시 그린다 (원판이 `step` 칸 돈 모양). 고른 폴더가 하드 폴더일 때만 — 그린 사각형, 아니면 `None`
fn paint_picker_art(
    cv: &mut Canvas<'_>,
    w: &Win,
    found: &TypeScan,
    geo: &browse::Geo,
    step: u32,
) -> Option<(u32, u32, u32, u32)> {
    let i = w.rows.item(w.sel)?;
    let (nm, it) = (w.l.name(i), w.l.item(i));
    let cell = vhd_cell_of(true, found, i, nm, it.dir, it.size, "");
    if geo.art.2 == 0 || !it.dir || cell.kind != shell::browse_ui::VHD_MARK {
        return None;
    }
    let h = shell::browse_ui::draw_art_at(cv, geo.art, &cell, step);
    Some((geo.art.0, geo.art.1, geo.art.0 + geo.art.2, geo.art.1 + h))
}

/// 시험판: 탐색기를 한 번 그려 화면에 올리는 데 걸린 시간을 기록에 남긴다 — 600 번마다 한 줄 (평균, 가장 길었던 한 번)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

fn paint_note(_ticks: u64, _tsc_hz: u64) {}

/// ROMtype 기록 저장의 서비스 요청 꼬리표 (아무도 기다리지 않음 — 완료는 버려짐)
const TYPES_TAG: u32 = 0xC000_0759;

/// 처음 한 번: 적어 둔 ROMtype 을 읽는다 (창이 뜬 뒤, 목록 다음에). 파일이 없으면 폴더를 만들어 둔다.
/// 넘겨받은 USB 는 걸어 두고 다음 바퀴에 받는다(`ticket`), 펌웨어 길은 바로 읽는다. 알아내기를 시작해도 되면 `true`
fn load_types(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    types: &mut shell::typecache::Store,
    ticket: &mut Option<u32>,
) -> bool {
    use shell::typecache::{CAP, PATH};
    if types.loaded {
        return true;
    }
    let Some(u) = st.storage() else {
        if st.vol_cur() != 0 {
            return true; // 펌웨어 길의 다른 볼륨: 부팅 볼륨으로 돌아왔을 때 읽음
        }
        types.loaded = true;
        match st.size(tsc_hz, PATH, scratch) {
            Some(n) if n > 0 && n <= CAP.min(CH) as u64 => {
                if let Some(got) = st.read(tsc_hz, 98, PATH, 0, n as usize, scratch) {
                    types.load(&scratch[..got.min(scratch.len())]);
                }
            }
            _ => {}
        }
        return false;
    };
    if !u.stick_present() {
        return true;
    }
    let Some(t) = *ticket else {
        *ticket = pickio::post(
            u,
            Ask::Read {
                path: PATH,
                off: 0,
                len: CAP.min(CH),
            },
        )
        .ok();
        return false;
    };
    match pickio::poll(t, tsc_hz) {
        Ans::Wait => return false,
        Ans::Gone
        | Ans::Done {
            status: io_svc::status::BUSY,
            ..
        } => {}
        Ans::Done {
            status: io_svc::status::OK,
            value,
        } => {
            let data = pickio::data();
            types.load(&data[..(value as usize).min(data.len())]);
        }
        Ans::Done { status, .. } => {
            types.loaded = true;
            if status == io_svc::status::NOT_FOUND {
                io_boot::allow_writes(); // 아직 적어 둔 것이 없음 — 처음 저장할 수 있게
            }
        }
    }
    *ticket = None;
    false
}

/// 새로 알아낸 것이 있으면 저장한다. 넘겨받은 USB 는 보내기만 하고 기다리지 않는다(MSX 가 멈추지 않게)
fn save_types(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    types: &mut shell::typecache::Store,
) {
    if !types.dirty {
        return;
    }
    match st.storage() {
        Some(u) => {
            io_boot::allow_writes();
            if u.client()
                .save(TYPES_TAG, shell::typecache::PATH, types.text())
                .is_ok()
            {
                types.dirty = false; // 바쁘면 다음에 창을 닫을 때 다시
            }
        }
        None => {
            let _ = st.save(tsc_hz, shell::typecache::PATH, types.text(), scratch);
            types.dirty = false;
        }
    }
}

/// F10 메뉴에서 여는 파일 고르기 창 (9.0.23 `open_browser`·`browser_key`). 어느 창인지는 [`Extra::kind`]
#[allow(clippy::too_many_arguments)]
pub fn pick(
    t: &BspToken,
    ui: &mut Ui<'_>,
    st: &mut dyn Vol,
    tsc_hz: u64,
    cart_buf: &mut [u8],
    path_out: &mut [u8; io_svc::PATH_MAX],
    ex: &mut Extra,
    pers: &mut Persist,
    mut tick: Option<Tick<'_>>,
) -> Option<Pick> {
    if !st.kbd_present() {
        return None;
    }
    let scratch = hal::uefi::alloc_pages(t, CH, false)?;
    let pmax = st.path_max();
    // 기다림 훅: 이 창에서 파일 서비스의 답을 기다리는 동안에도 `tick` 이 MSX 를 돌린다. 창 자신도 같은 날 포인터로 부른다
    // SAFETY: 수명만 지운다 — 훅은 `_hook` 이 버려질 때(이 함수를 나갈 때) 떼므로 `tick` 보다 오래 남지 않는다
    let body: Option<*mut TickBody> = tick
        .take()
        .map(|f| unsafe { core::mem::transmute::<Tick<'_>, *mut TickBody>(f) });
    let mut proxy = body.map(|p| {
        // SAFETY: 위와 같다. 훅과 이 부름은 메인 코어 한 줄기에서 번갈아만 불린다
        // 창이 직접 부르는 동안에도 "도는 중": 그 프레임 속의 기다림(SRAM 저장)이 `tick` 을 겹쳐 부르지 않게
        move |st: &mut dyn Vol, back: &mut [u32]| {
            hooks(|h| h.running = true);
            let r = unsafe { (*p)(st, back) };
            hooks(|h| h.running = false);
            r
        }
    });
    let mut tick: Option<Tick<'_>> = proxy.as_mut().map(|f| f as Tick<'_>);
    if let Some(p) = body {
        let k = Hook {
            tick: p,
            screen: Some(HookScreen {
                back: ui.back.as_mut_ptr(),
                back_len: ui.back.len(),
                t,
                gop: ui.gop,
                mn: ui.mn,
                direct: ui.direct,
            }),
            over: Over::None,
        };
        hooks(|h| h.hook = Some(k));
    }
    let _hook = HookGuard;
    let mut types_ticket = None;
    let kind = ex.kind;
    let behind = ui.behind;
    let mut w = Win {
        l: Listing::new(),
        rows: Rows::new(),
        dir: Txt::new(),
        sel: 0,
        top: 0,
        in_vols: false,
        error: false,
        av: None,
        pend: None,
        auto_key: 0,
        gone: false,
    };
    if let Some((list, idx)) = pers.big.take() {
        w.l.set_big(list);
        w.rows.set_big(idx);
    }
    // 마지막 폴더 (9.0.23 `open_browser`): 그 드라이브가 없거나 창의 맨 위 밖이면 처음 폴더. 처음 폴더도 없으면 만듦
    let mem = pers.places.pos[kind.mem()];
    let vol = usize::from(mem.vol);
    let vol = if vol < drive_count(st, kind).max(1) {
        vol
    } else {
        0
    };
    if vol != st.vol_cur() {
        st.vol_select(vol);
    }
    let root = st.drive_root(kind, vol);
    let start = if vol == usize::from(mem.vol) && browse::path_under(mem.dir(), root) {
        mem.dir()
    } else {
        root
    };
    // 최근 파일 (`Extra::auto`): 그 파일의 폴더를 열고 목록이 오면 그 줄에 대고 키. 아니면 마지막 폴더 — 어느 쪽이든 창부터 띄운다
    let mut from_recent = false; // 최근 파일 열기: DB 에 없어도 종류를 묻지 않음 (9.0.23 `cart_ask_ok = 0`)
    if let Some((n, key)) = ex.auto.take() {
        let p = core::str::from_utf8(&ex.path_auto[..n.min(io_svc::PATH_MAX)]).unwrap_or("");
        let (d, f) = p.rsplit_once('/').unwrap_or(("", p));
        from_recent = key != 0;
        if d.len() <= io_svc::PATH_MAX {
            open_dir(
                st,
                &mut pers.dirs,
                kind,
                d,
                &mut w,
                Land::Auto(Txt::from(f), key),
                Miss::Close,
            );
        } else {
            w.gone = true;
        }
    } else {
        // 가상 하드 창: 마지막 자리가 하드 폴더 안이면(예전 판은 그 안의 파일을 골랐음) 가장 바깥 하드 폴더의 부모에서 그 폴더 줄로
        let mut at: Txt<{ io_svc::PATH_MAX }> = Txt::from(start);
        let mut sel: Txt<{ io_svc::NAME_BYTES }> = Txt::from(mem.sel());
        let mut top = mem.top;
        if matches!(kind, Kind::Vhd(_)) {
            let mut d: Txt<{ io_svc::PATH_MAX }> = Txt::from(start);
            while !d.as_str().eq_ignore_ascii_case(root) && browse::path_under(d.as_str(), root) {
                let up: Txt<{ io_svc::PATH_MAX }> = Txt::from(menu::parent_dir(d.as_str()));
                if up.as_str() == d.as_str() {
                    break;
                }
                if hard_folder(st, tsc_hz, scratch, d.as_str(), pmax) {
                    sel = Txt::from(d.as_str().rsplit('/').next().unwrap_or(""));
                    (at, top) = (up, 0);
                }
                d = up;
            }
        }
        open_dir(
            st,
            &mut pers.dirs,
            kind,
            at.as_str(),
            &mut w,
            Land::Name(sel, top),
            Miss::Home,
        );
    }
    let mut prev = [0u8; 8];
    let mut ut = shell::typepick::UserTypes::new(); // 탐색기에서 F4 로 고른 롬 종류 (9.0.23 `user_type`)
    let mut vb = Vb::None; // 가상 하드 폴더 창의 묻기·새로 만들기·설정 (Enter)
    let mut del_armed: Option<(usize, u8)> = None; // 마운트 해제(F4)·폴더 삭제(Del)를 한 번 누른 (줄, 키) — 같은 줄에서 같은 키를 한 번 더 누르면 실행
    let mut note: Txt<160> = Txt::new(); // 창 위 알림 (다음 키까지)
    let mut scan = TypeScan::new(); // 목록의 ROMtype 칸
    let mut info = core::mem::take(&mut pers.info); // 오른쪽 정보 칸
    info.open(st.vol_cur());
    info.off = pers.places.info_off;
    let mut busy_at = hal::time::tsc(); // 마지막 입력
    let (mut spin_at, mut spin) = (hal::time::tsc(), 0u32); // 가상 하드 창 원판 움직임: 마지막으로 돈 때, 돈 칸
    let mut typed = browse::TypeAhead::default(); // 이어 친 글자 (a → ab → abc … 그 이름으로)
    if let Some(o) = ex.vhd_open.take() {
        // 용량 부족 안내 창의 [설정 열기]: 그 폴더의 위 폴더를 열고 설정 창을 (용량을 미리 채워, 잠금 없이) 띄운다 (9.0.23 `vn_open_settings`)
        let p = core::str::from_utf8(&o.path[..o.len.min(io_svc::PATH_MAX)]).unwrap_or("");
        if o.vol != st.vol_cur() {
            st.vol_select(o.vol);
        }
        let up = menu::parent_dir(p);
        if up.len() <= io_svc::PATH_MAX {
            open_dir(
                st,
                &mut pers.dirs,
                kind,
                up,
                &mut w,
                Land::At(0, 0),
                Miss::Home,
            );
            let f = vb_form(
                st,
                tsc_hz,
                scratch,
                false,
                p,
                o.mb,
                o.kind,
                ex.vhd_slot.unwrap_or(0),
            );
            vb = Vb::Form(f, shell::toolwin::Txt::from(p));
        }
    }
    let mut redraw = true;
    // 창은 그대로이고 그 뒤 MSX 화면만 바뀐 곳: 창을 다시 그리지 않고 그려 둔 창 그림만 그 위에 다시 얹는다
    let mut msx_dirty: Option<(u32, u32, u32, u32)> = None;
    // 드라이브 풀다운 (9.0.23 8.6.2 F2 `drv_dd_open`): 열려 있으면 고른 드라이브, 마지막으로 그린 줄 자리
    let mut dd: Option<usize> = None;
    let mut dd_geo = DriveDd::default();
    let mut geo = browse::Geo::default();
    // 마우스 (9.0.23 `mouse_frame`·`hc_sel`): 포인터 자리, 아직 안 쓴 휠 줄
    let mut pt: Option<(i32, i32)> = None;
    let mut wheel = 0i32;
    // 고른 것. 창을 닫을 때(고르기·Esc) 지금 자리를 기억한다 (9.0.23 `browse_remember`)
    // MIDI 파일 고르기: 왼쪽 연주 목록 (부르는 쪽이 빌려 줌)
    let mut mid = (kind == Kind::Mid).then(|| ex.mid_list.take()).flatten().map(|list| MidPick {
        list,
        left: false,
        marks: [0; shell::midilist::LIST_MAX],
        nm: 0,
        dir: 0,
        playing: ex.mid_playing,
    });
    let picked: Option<Pick> = 'win: loop {
        if w.gone {
            ex.auto_missing = true;
            break 'win None;
        }
        redraw |= hooks(|h| core::mem::take(&mut h.redraw));
        if redraw {
            redraw = false;
            let sc = ui.scale();
            let all = (0, 0, ui.mn.w, ui.mn.h);
            let from = hal::time::tsc();
            msx_dirty = None;
            let n = (ui.mn.w * ui.mn.h) as usize;
            let was = geo.win;
            match pers.layer(t, n) {
                // 창을 따로 한 장에 한 번 그리고 MSX 화면 위에 얹는다
                Some(layer) => {
                    layer.fill(LAYER_EMPTY);
                    let mut cv = Canvas {
                        buf: &mut layer[..],
                        w: ui.mn.w,
                        h: ui.mn.h,
                        bgr: ui.mn.bgr,
                    };
                    (geo, dd_geo) = paint_picker(
                        &mut cv,
                        &*st,
                        sc,
                        &w,
                        &ut,
                        kind,
                        dd,
                        &vb,
                        note.as_str(),
                        pt,
                        behind,
                        &scan,
                        mid.as_ref(),
                        &mut info,
                    );
                    lay(ui.back, layer, ui.mn.w, all);
                    ui.show(t, all);
                    crate::usbled::redraw();
                    hook_over(Over::Layer(layer.as_ptr(), layer.len()));
                }
                None => {
                    ui.paint(t, |cv| {
                        (geo, dd_geo) = paint_picker(
                            cv,
                            &*st,
                            sc,
                            &w,
                            &ut,
                            kind,
                            dd,
                            &vb,
                            note.as_str(),
                            pt,
                            behind,
                            &scan,
                            mid.as_ref(),
                            &mut info,
                        );
                        all
                    });
                    hook_over(Over::Direct);
                }
            }
            paint_note(hal::time::tsc() - from, tsc_hz);
            w.top = geo.top;
            // 창이 좁아지거나 옮겨 가면(빈 폴더라 정보 칸이 빠질 때 등) 앞 그림이 남는다: 뒤의 MSX 화면을 다시 그리게 한다
            if was.2 != 0 && geo.win != was {
                ui.restore_behind();
            }
        } else if let Some(r) = msx_dirty.take()
            && let Some(layer) = pers.layer_ready()
        {
            lay(ui.back, layer, ui.mn.w, r);
            ui.show(t, r);
            crate::usbled::redraw();
        }
        // 마우스 한 번: 가리키면 그 줄을 고르고, 고른 줄을 누르면 Enter, 오른쪽 단추 = Esc, 휠 = ↑/↓
        let mut from_mouse = 0u8;
        if let Some(p) = ui.ptr.and_then(core::cell::Cell::take) {
            if p.moved || p.press != 0 {
                let (gx, gy, gw, gh) = geo.win;
                let outside = |(x, y): (i32, i32)| {
                    x < gx as i32
                        || y < gy as i32
                        || x + 32 >= (gx + gw) as i32
                        || y + 48 >= (gy + gh) as i32
                };
                if p.press != 0 || pt.is_some_and(outside) {
                    ui.restore_behind();
                }
                pt = Some((p.x, p.y));
                redraw = true;
            }
            wheel = p.wheel;
            let free = matches!(vb, Vb::None);
            let (mx, my) = (p.x.max(0) as u32, p.y.max(0) as u32);
            if dd.is_some() {
                // 풀다운이 열려 있으면 그것만: 가리키면 고름, 누르면 적용, 밖을 누르거나 오른쪽 단추 = 닫기 (9.0.23 `hc_ddsel`·`hc_ddclose`)
                match dd_geo.row_at(mx, my) {
                    Some(v) => {
                        if p.moved || p.press & 1 != 0 {
                            dd = Some(v);
                        }
                        if p.press & 1 != 0 {
                            from_mouse = K_ENTER;
                        }
                    }
                    None if p.press & 1 != 0 => from_mouse = K_ESC,
                    None => {}
                }
            } else if free
                && let Some(m) = mid.as_mut()
                && let (true, at) = shell::midilist::hit(
                    ui.mn.w,
                    ui.mn.h,
                    shell::browse_ui::mid_win(ui.mn.w, ui.mn.h),
                    &m.list,
                    p.x,
                    p.y,
                )
            {
                // MIDI 연주 목록(왼쪽 칸): 누르면 그 곡을 고르고 키도 왼쪽으로, 고른 곡을 한 번 더 누르면 그 곡부터 연주. 휠도 왼쪽 목록을
                if !m.list.is_empty() && (p.press & 1 != 0 || wheel != 0) {
                    m.left = true;
                    redraw = true;
                }
                if p.press & 1 != 0
                    && let Some(i) = at
                {
                    if i == m.list.sel {
                        from_mouse = K_ENTER;
                    }
                    m.list.sel = i;
                }
            } else if free && geo.on_chip(p.x, p.y) && p.press & 1 != 0 {
                from_mouse = K_F2;
            } else if free
                && p.press & 1 != 0
                && let Some(k) = geo.key_at(p.x, p.y)
            {
                from_mouse = k;
            } else if free && let Some(i) = geo.row_at(p.x, p.y) {
                // MIDI 고르기에서 키가 왼쪽에 있었으면 이 누름은 오른쪽으로 옮기기만 (바로 넣지 않게)
                let was_left = mid.as_ref().is_some_and(|m| m.left);
                if p.press & 1 != 0
                    && let Some(m) = mid.as_mut()
                {
                    m.left = false;
                }
                if p.press & 1 != 0 && i == w.sel && !was_left {
                    from_mouse = K_ENTER;
                }
                if p.moved || p.press & 1 != 0 {
                    w.sel = i;
                }
            }
            if p.press & 2 != 0 {
                from_mouse = K_ESC;
            }
        }
        // 키 한 번(보고 사이의 새 누름만) — 최근 파일이면 정해 둔 키를 먼저
        let pressed = if w.auto_key != 0 {
            core::mem::take(&mut w.auto_key)
        } else if from_recent && w.pend.is_none() && matches!(vb, Vb::None) {
            break 'win None; // 최근 파일의 키가 창을 닫지 못했으면(열 수 없음) 닫는다
        } else if from_mouse != 0 {
            from_mouse
        } else if wheel != 0 {
            let k = if wheel > 0 { K_UP } else { K_DOWN };
            wheel -= wheel.signum();
            redraw = true;
            k
        } else {
            next_key(st, &mut prev, &mut ex.hot)
        };
        if pressed == 0 && ex.hot.act.is_some() {
            break 'win None; // 단축키: 창을 닫고 부르는 쪽이 그 일을 (9.0.23 `key_event`)
        }
        if pressed == K_HELP {
            use shell::scrhelp as h;
            let topic = match kind {
                Kind::Rom(_) | Kind::Any => h::ROM,
                Kind::Disk(_) => h::DISK_PICK,
                Kind::Tape => h::TAPE,
                Kind::Hard(_) | Kind::Vhd(_) => h::HARD_PICK,
                Kind::Mid => h::MIDI_PICK,
            };
            pick_help(
                t,
                ui,
                st,
                &mut prev,
                &mut ex.hot,
                tick.as_deref_mut().map(|f| f as Tick<'_>),
                &mut pers.help_save,
                topic,
            );
            redraw = true;
            continue;
        }
        if pressed == 0 {
            match tick.as_deref_mut() {
                Some(f) => {
                    if let Some(r) = f(st, &mut *ui.back) {
                        if pers.layer_ready().is_some() {
                            msx_dirty = Some(msx_dirty.map_or(r, |o| {
                                (o.0.min(r.0), o.1.min(r.1), o.2.max(r.2), o.3.max(r.3))
                            }));
                        } else {
                            redraw = true;
                        }
                    }
                }
                None => core::hint::spin_loop(),
            }
            // 입력이 0.25초 없으면 보이는 롬의 종류를 알아냄 (9.0.23 `probe_tick`): 한 바퀴에 한 조각만 읽어 기계가 멈추지 않게
            let free = matches!(vb, Vb::None) && dd.is_none();
            // MSX 가 돌고 있으면 프레임을 마친 바로 뒤(4 ms 안)에만: USB 한 조각 읽기(~10 ms)가 다음 프레임을 밀지 않게
            let after_frame = tick.is_none()
                || hal::time::tsc().wrapping_sub(FRAME_AT.load(Ordering::Relaxed)) < tsc_hz / 250;
            // 오는 중인 목록이 먼저다 (입력을 기다리지 않고)
            if let Some(pend) = w.pend.as_mut() {
                if tick.is_none()
                    && let Some(u) = st.storage()
                {
                    pump(u, None, None); // 보통은 `tick` 안의 `pump` 가 완료를 꺼낸다
                }
                let (had, item) = (w.l.len(), w.rows.item(w.sel));
                pend.moved |= w.sel != pend.sel;
                let step =
                    pend.load
                        .step(st, tsc_hz, scratch, &mut pers.dirs, &mut w.l, after_frame);
                // 온 만큼 바로 보인다
                if matches!(step, picklist::Step::Wait) && w.l.len() != had {
                    let (moved, from, first) = (pend.moved, pend.from, !pend.shown);
                    pend.shown = true;
                    w.regrow(st, kind, item.filter(|_| moved));
                    if let Some(p) = w.pend.as_mut() {
                        p.sel = w.sel;
                    }
                    if first {
                        crate::bootlog::diag_note(format_args!(
                            "picker: first part {} entries after {} ms",
                            w.l.len(),
                            (hal::time::tsc() - from) / (tsc_hz / 1000).max(1)
                        ));
                    }
                    scan.clear();
                    redraw = true;
                }
                if !matches!(step, picklist::Step::Wait)
                    && let Some(done) = w.pend.take()
                {
                    let ok = matches!(step, picklist::Step::Done);
                    crate::bootlog::diag_note(format_args!(
                        "picker: folder \"{}\" drive {} {}",
                        w.dir.as_str(),
                        st.vol_cur(),
                        if ok { "opened" } else { "NOT opened" }
                    ));
                    if ok {
                        match done.land {
                            land @ Land::Auto(..) => w.land(st, kind, land),
                            // 받는 동안 사람이 줄을 옮겼으면 그 항목에 그대로
                            _ if done.moved => w.regrow(st, kind, item),
                            land => w.land(st, kind, land),
                        }
                        crate::bootlog::diag_note(format_args!(
                            "picker: listed {} shown {} in {} ms",
                            w.l.len(),
                            w.rows.entries(),
                            (hal::time::tsc() - done.from) / (tsc_hz / 1000).max(1)
                        ));
                    } else {
                        w.missed(st, tsc_hz, scratch, &mut pers.dirs, kind, done.miss);
                    }
                    scan.clear();
                    redraw = true;
                }
                continue;
            }
            // 가상 하드 창: 보이는 폴더에 X86MSX.VHD 가 있는지 하나씩 알아 보라색으로 (한 바퀴에 하나, 기다리지 않음)
            if matches!(kind, Kind::Vhd(_))
                && free
                && after_frame
                && !w.in_vols
                && w.av.is_none()
                && hal::time::tsc() - busy_at > tsc_hz / 8
                && scan.vhd_step(st, tsc_hz, scratch, &w, &geo, pmax)
            {
                redraw = true;
            }
            // 가상 하드 창: 고른 하드 폴더의 그림에서 원판이 돌고 읽기 팔이 흔들린다 — 그림 자리만 초당 12 번쯤 다시 그림 (창 전체는 그대로)
            if matches!(kind, Kind::Vhd(_))
                && free
                && !redraw
                && note.is_empty()
                && !w.in_vols
                && w.av.is_none()
                && geo.art.2 > 0
                && hal::time::tsc().wrapping_sub(spin_at) > tsc_hz / 12
            {
                spin_at = hal::time::tsc();
                let sc = ui.scale();
                let (mw, mh, bgr) = (ui.mn.w, ui.mn.h, ui.mn.bgr);
                if let Some(layer) = pers.layer(t, (mw * mh) as usize) {
                    let mut cv = Canvas {
                        buf: &mut layer[..],
                        w: mw,
                        h: mh,
                        bgr,
                    };
                    if let Some(rc) = paint_picker_art(&mut cv, &w, &scan, &geo, spin) {
                        spin = (spin + 1) % shell::hddraw::PLATTER_STEPS;
                        let under_ptr = pt.is_some_and(|(px, py)| {
                            px < rc.2 as i32
                                && px + (12 * sc) as i32 > rc.0 as i32
                                && py < rc.3 as i32
                                && py + (17 * sc) as i32 > rc.1 as i32
                        });
                        if under_ptr {
                            redraw = true;
                        } else {
                            lay(ui.back, layer, mw, rc);
                            ui.show(t, rc);
                        }
                    }
                }
            }
            // 그다음 ROMtype 기록 읽기 (롬 창만)
            if matches!(kind, Kind::Rom(_))
                && !(after_frame
                    && load_types(st, tsc_hz, scratch, &mut pers.types, &mut types_ticket))
            {
                continue;
            }
            // 정보 칸의 일 한 조각. 걸어 두는 읽기 자리는 하나라, ROMtype 읽기가 걸려 있으면 그것부터
            if free && after_frame && !w.in_vols && scan.req.is_none() {
                let side = info.side(kind, w.in_vols);
                if side == Some(true) && info.select(picked_file(&w)) {
                    redraw = true;
                }
                match info.step(t, st, tsc_hz, scratch, kind) {
                    crate::infopane::Step::Idle => {}
                    crate::infopane::Step::Busy => continue,
                    crate::infopane::Step::Window => {
                        redraw = true;
                        continue;
                    }
                    crate::infopane::Step::Panel => {
                        // 정보 칸 자리만 다시 그린다. 알림·마우스 포인터가 걸리면 창 전체를
                        let (mw, mh, bgr) = (ui.mn.w, ui.mn.h, ui.mn.bgr);
                        let (gx, gy, gw, gh) = geo.side;
                        let under_ptr = pt.is_some_and(|(px, py)| {
                            px + (12 * ui.scale()) as i32 > gx as i32
                                && px < (gx + gw) as i32
                                && py + (17 * ui.scale()) as i32 > gy as i32
                                && py < (gy + gh) as i32
                        });
                        match pers.layer(t, (mw * mh) as usize) {
                            Some(layer) if gw > 0 && note.is_empty() && !under_ptr => {
                                let mut cv = Canvas {
                                    buf: &mut layer[..],
                                    w: mw,
                                    h: mh,
                                    bgr,
                                };
                                info.draw(&mut cv, geo.side);
                                let rc = (gx, gy, gx + gw, gy + gh);
                                lay(ui.back, layer, mw, rc);
                                ui.show(t, rc);
                                crate::usbled::redraw();
                            }
                            _ => redraw = gw > 0,
                        }
                        continue;
                    }
                }
            }
            // MIDI 파일 고르기도 같은 길로: 보이는 곡의 종류(GS·XG …)를 앞부분만 읽어 알아내고 그 줄만 다시 그린다 (입력이 1/8 초 없을 때)
            if free
                && after_frame
                && !w.in_vols
                && w.av.is_none()
                && matches!(kind, Kind::Rom(_) | Kind::Mid)
                && hal::time::tsc() - busy_at > tsc_hz / if kind == Kind::Mid { 8 } else { 4 }
            {
                let from = hal::time::tsc();
                let found = if kind == Kind::Mid {
                    scan.mid_step(&mut pers.mtypes, st, tsc_hz, scratch, &w, &geo, pmax)
                } else {
                    scan.step(
                        t,
                        &mut pers.types,
                        st,
                        tsc_hz,
                        scratch,
                        cart_buf.len(),
                        &w,
                        &geo,
                        pmax,
                    )
                };
                scan_note(hal::time::tsc() - from, tsc_hz, found);
                // 새로 알아낸 ROMtype 은 그 줄만 다시 그린다 (창 전체를 다시 그리지 않게). 알림 글이 떠 있거나 마우스 포인터가 그 줄에 걸리면 창 전체를
                let fresh = scan.take_fresh();
                if found && !redraw {
                    let sc = ui.scale();
                    let (mw, mh, bgr) = (ui.mn.w, ui.mn.h, ui.mn.bgr);
                    let mut whole = !note.is_empty();
                    if let (false, Some((items, n)), Some(layer)) =
                        (whole, fresh, pers.layer(t, (mw * mh) as usize))
                    {
                        for &i in &items[..n] {
                            let mut own = false; // F4 로 직접 고른 종류가 있으면 그 글이 보이므로 바뀔 것이 없다
                            ut.in_dir(w.dir.as_str(), |name, _| own |= name == w.l.name(i));
                            let Some(r) =
                                (geo.top..geo.top + geo.vis).find(|&r| w.rows.item(r) == Some(i))
                            else {
                                continue;
                            };
                            if own {
                                continue;
                            }
                            let mut cv = Canvas {
                                buf: &mut layer[..],
                                w: mw,
                                h: mh,
                                bgr,
                            };
                            let Some(rc) = paint_picker_row(
                                &mut cv,
                                &w,
                                kind,
                                &scan,
                                behind.is_some(),
                                &geo,
                                r,
                                mid.as_ref(),
                                info.side(kind, w.in_vols),
                            ) else {
                                whole = true;
                                break;
                            };
                            let under_ptr = pt.is_some_and(|(px, py)| {
                                px < rc.2 as i32
                                    && px + (12 * sc) as i32 > rc.0 as i32
                                    && py < rc.3 as i32
                                    && py + (17 * sc) as i32 > rc.1 as i32
                            });
                            if under_ptr {
                                whole = true;
                                break;
                            }
                            lay(ui.back, layer, mw, rc);
                            ui.show(t, rc);
                        }
                        crate::usbled::redraw();
                    } else {
                        whole = true;
                    }
                    redraw = whole;
                }
            }
            continue;
        }
        redraw = true;
        busy_at = hal::time::tsc();
        scan.stop(); // 키 처리가 목록을 바꿀 수 있음
        info.stop();
        ui.restore_behind();
        note.clear();
        let shift = prev[0] & 0x22 != 0;
        if let Some(d) = dd {
            let last = drive_count(st, kind).saturating_sub(1);
            match pressed {
                K_ESC | K_F2 | K_LEFT => dd = None,
                K_UP => dd = Some(d.saturating_sub(1)),
                K_DOWN => dd = Some((d + 1).min(last)),
                K_ENTER => {
                    // 고른 드라이브로 (9.0.23 `drv_dd_apply`)
                    dd = None;
                    w.pick_drive(st, &mut pers.dirs, kind, d.min(last));
                    scan.clear();
                }
                _ => {}
            }
            continue;
        }
        let n = drive_count(st, kind);
        if pressed == K_F1 && matches!(vb, Vb::None) && info.side(kind, w.in_vols).is_some() {
            info.off = !info.off;
            pers.places.info_off = info.off;
            continue;
        }
        if pressed == K_F2 && matches!(vb, Vb::None) && n > 0 {
            dd = Some(st.vol_cur().min(n - 1));
            continue;
        }
        if !matches!(vb, Vb::None) {
            // 목록이 오기 전에는 Esc 만 (저장이 목록을 본다)
            if w.pend.is_some() && pressed != K_ESC {
                continue;
            }
            // 가상 하드 폴더 창이 열려 있는 동안 키는 그 창만 받는다 (9.0.23 `vb_key_i`)
            let code = shell::vhdform::hid_to_set1(pressed);
            let drive = ex.vhd_slot.unwrap_or(0);
            let cur = w.dir.as_str();
            vb = match core::mem::replace(&mut vb, Vb::None) {
                Vb::Ask(mut a, p) => match a.key(code) {
                    shell::vhdform::AskEv::Stay => Vb::Ask(a, p),
                    shell::vhdform::AskEv::Cancel => Vb::None,
                    shell::vhdform::AskEv::New => Vb::Form(
                        vb_form(st, tsc_hz, scratch, true, cur, 32, 0, drive),
                        shell::toolwin::Txt::new(),
                    ),
                    shell::vhdform::AskEv::This => {
                        // 이 폴더로: 용량은 폴더 안 파일보다 크게 (9.0.23 `vb_key_i` — 설정 창을 열며 읽은 `vb_fold_mb`)
                        let mut f = vb_form(st, tsc_hz, scratch, false, p.as_str(), 32, 0, drive);
                        f.above_folder();
                        Vb::Form(f, p)
                    }
                },
                Vb::Form(mut f, p) => match f.key(code, shift) {
                    shell::vhdform::FormEv::Stay => Vb::Form(f, p),
                    shell::vhdform::FormEv::Cancel => Vb::None,
                    shell::vhdform::FormEv::Save => {
                        if vb_save(st, tsc_hz, scratch, &mut f, cur, p.as_str(), &w.l, ex) {
                            break 'win Some(Pick::Hard); // 저장 = 설정 파일을 쓰고 그 드라이브에 연결 (부르는 쪽이 `ex.vhd` 로 이어 감)
                        }
                        Vb::Form(f, p)
                    }
                },
                Vb::None => Vb::None,
            };
            continue;
        }
        // MIDI 파일 고르기의 두 칸 (마스터님 2026-12-12): 오른쪽 Space 표시 · Enter 목록에 넣기 · Tab 칸 바꾸기, 왼쪽 Enter 그 곡부터 · Del 빼기
        if let Some(m) = mid.as_mut() {
            let sig = dir_sig(w.dir.as_str());
            if sig != m.dir {
                (m.dir, m.nm) = (sig, 0); // 다른 폴더: 표시는 그 폴더 것만
            }
            if m.left && pressed != K_ESC {
                match pressed {
                    K_UP => m.list.sel = m.list.sel.saturating_sub(1),
                    K_DOWN if m.list.sel + 1 < m.list.len() => m.list.sel += 1,
                    K_ENTER if !m.list.is_empty() => {
                        ex.mid_start = Some(m.list.sel);
                        break 'win None;
                    }
                    // Space = 표시 반전 (다음 줄로), Del = 표시한 곡들만 목록에서 뺌 — USB 파일은 그대로 (마스터님 2026-12-13)
                    K_SPACE if !m.list.is_empty() => {
                        m.list.toggle(m.list.sel);
                        if m.list.sel + 1 < m.list.len() {
                            m.list.sel += 1;
                        }
                    }
                    // 표시가 없으면 고른 줄 하나를 (마스터님 2026-12-13)
                    K_DEL if !m.list.is_empty() => {
                        if m.list.marks() == 0 {
                            m.list.toggle(m.list.sel);
                        }
                        // 지금 곡의 번호를 빠진 곡에 맞춘다 (지금 곡을 빼면 그 곡은 끝까지 울고 멈춤)
                        m.playing = m.list.remove_marked(m.playing);
                    }
                    K_TAB | K_RIGHT => m.left = false,
                    _ => {}
                }
                continue;
            }
            let item = w.item().filter(|_| w.av.is_none() && !w.in_vols);
            match pressed {
                K_TAB => {
                    m.left = true; // 목록이 비어 있어도 칸은 옮김 (안내 글이 보임)
                    continue;
                }
                K_SPACE => {
                    if let Some(i) = item.filter(|&i| !w.l.item(i).dir) {
                        m.toggle(i);
                        w.sel = (w.sel + 1).min(w.rows.len().saturating_sub(1));
                    }
                    continue;
                }
                K_ENTER if m.nm > 0 || item.is_some_and(|i| !w.l.item(i).dir) => {
                    let one = m.nm == 0; // 표시 없이 파일 하나에서 Enter = 넣고 바로 연주 (마스터님 2026-12-13)
                    let (ok, bad) = mid_add(st, tsc_hz, scratch, pmax, &w, m, item);
                    if ok > 0 {
                        m.list.sel = m.list.len() - ok; // 넣은 첫 곡
                        if one {
                            ex.mid_start = Some(m.list.sel);
                            break 'win None;
                        }
                        m.left = true; // 넣은 뒤엔 연주 목록으로 (노란 줄도 그쪽으로 — 마스터님 2026-12-13)
                    }
                    let mut t2: Txt<120> = Txt::new();
                    let _ = core::fmt::Write::write_fmt(
                        &mut t2,
                        format_args!(
                            "{ok}{}",
                            shell::browse_ui::pick("곡을 연주 목록에 넣었습니다", " added to the playlist", " 曲をリストに追加")
                        ),
                    );
                    if bad > 0 {
                        let _ = core::fmt::Write::write_fmt(
                            &mut t2,
                            format_args!(
                                " · {bad}{}",
                                shell::browse_ui::pick("곡 못 넣음 (너무 크거나 목록이 참)", " not added (too big or list full)", " 曲は追加できず")
                            ),
                        );
                    }
                    note.push(t2.as_str());
                    continue;
                }
                _ => {}
            }
        }
        if let Some(s) = browse::nav(pressed, w.sel, w.rows.len(), geo.vis.max(1)) {
            w.sel = s;
            continue;
        }
        let item = w.item();
        let plain = !w.in_vols && w.av.is_none() && w.pend.is_none();
        if !matches!(pressed, K_DEL | K_F4) {
            del_armed = None;
        }
        match pressed {
            // 가상 하드 창의 Ins = 폴더 추가 (새 가상 하드 폴더 만들기 창)
            K_INS if matches!(kind, Kind::Vhd(_)) && plain => {
                vb = Vb::Form(
                    vb_form(
                        st,
                        tsc_hz,
                        scratch,
                        true,
                        w.dir.as_str(),
                        32,
                        0,
                        ex.vhd_slot.unwrap_or(0),
                    ),
                    shell::toolwin::Txt::new(),
                );
            }
            // 가상 하드 창의 Del = 폴더 삭제: **빈 폴더만** 지운다 (파일이 든 폴더는 못 지움 — 사용자 파일을 지우지 않게).
            // 실수 막기: 같은 줄에서 Del 을 한 번 더 눌러야 지운다
            K_DEL if matches!(kind, Kind::Vhd(_)) && plain => {
                let Some(i) = item.filter(|&i| w.l.item(i).dir) else {
                    continue;
                };
                let mut full = [0u8; io_svc::PATH_MAX];
                let Some(n) = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax) else {
                    continue;
                };
                let fp = core::str::from_utf8(&full[..n]).unwrap_or("");
                if del_armed != Some((w.sel, K_DEL)) {
                    del_armed = Some((w.sel, K_DEL));
                    note.push(shell::browse_ui::pick(
                        "Del 을 한 번 더 누르면 폴더를 지웁니다 (빈 폴더만)",
                        "Press Del again to delete the folder (empty folders only)",
                        "もう一度 Del でフォルダを削除 (空のフォルダのみ)",
                    ));
                } else {
                    del_armed = None;
                    if st.remove(tsc_hz, fp, scratch) == SaveRes::Saved {
                        let (dir, top, sel) = (w.dir, w.top, w.sel);
                        picklist::forget(st, &mut pers.dirs, dir.as_str());
                        open_dir(
                            st,
                            &mut pers.dirs,
                            kind,
                            dir.as_str(),
                            &mut w,
                            Land::At(sel, top),
                            Miss::Error,
                        );
                        scan = TypeScan::new();
                        note.push(shell::browse_ui::pick(
                            "폴더를 지웠습니다",
                            "Folder deleted",
                            "フォルダを削除しました",
                        ));
                    } else {
                        note.push(shell::browse_ui::pick("폴더를 지우지 못했습니다 (파일이 들어 있으면 지울 수 없습니다 — 마운트만 풀려면 F4)", "Could not delete (folders with files cannot be deleted - F4 only unmounts)", "削除できません (ファイルがあるフォルダは削除不可 - マウント解除は F4)"));
                    }
                }
            }
            // 가상 하드 창의 F4 = 그 하드 폴더의 마운트 해제: 설정 파일 X86MSX.VHD 만 지운다 (폴더 안 파일은 그대로 → 보통 폴더).
            // 실수 막기: 같은 줄에서 F4 를 한 번 더 눌러야 지운다
            K_F4 if matches!(kind, Kind::Vhd(_)) && plain => {
                let Some(i) = item.filter(|&i| w.l.item(i).dir) else {
                    continue;
                };
                let mut full = [0u8; io_svc::PATH_MAX];
                let mut cb = [0u8; io_svc::PATH_MAX];
                let Some(cn) = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax)
                    .and_then(|n| {
                        menu::join_max(
                            core::str::from_utf8(&full[..n]).unwrap_or(""),
                            msx_core::vhd::VHD_CFG,
                            &mut cb,
                            pmax,
                        )
                    })
                else {
                    continue;
                };
                let cp = core::str::from_utf8(&cb[..cn]).unwrap_or("");
                if st.size(tsc_hz, cp, scratch).is_none() {
                    del_armed = None;
                    scan.vhd_unmarked(i);
                    note.push(shell::browse_ui::pick(
                        "마운트된 폴더가 아닙니다 (가상 하드 표시가 없음)",
                        "Not a mounted folder (no virtual hard mark)",
                        "マウントされたフォルダではありません",
                    ));
                    redraw = true;
                } else if del_armed != Some((w.sel, K_F4)) {
                    del_armed = Some((w.sel, K_F4));
                    note.push(shell::browse_ui::pick(
                        "F4 를 한 번 더 누르면 마운트를 해제합니다 (X86MSX.VHD 만 지움)",
                        "Press F4 again to unmount (deletes X86MSX.VHD only)",
                        "もう一度 F4 でマウント解除 (X86MSX.VHD のみ削除)",
                    ));
                } else {
                    del_armed = None;
                    let ok = st.remove(tsc_hz, cp, scratch) == SaveRes::Saved;
                    if ok {
                        scan.vhd_unmarked(i); // 보라색 → 그냥 폴더 색
                    }
                    note.push(if ok {
                        shell::browse_ui::pick(
                            "마운트를 해제했습니다",
                            "Unmounted",
                            "マウントを解除しました",
                        )
                    } else {
                        shell::browse_ui::pick(
                            "마운트를 해제하지 못했습니다",
                            "Could not unmount",
                            "マウントを解除できませんでした",
                        )
                    });
                }
            }
            K_ESC => {
                ex.cancelled = true;
                break 'win None;
            }
            // Backspace = 위 폴더
            K_BACKSPACE => {
                w.go_up(st, &mut pers.dirs, kind);
                scan.clear();
            }
            // 가상 하드 창에 폴더가 하나도 없을 때 Enter = 새 가상 하드 만들기
            K_ENTER if matches!(kind, Kind::Vhd(_)) && plain && w.rows.is_empty() => {
                vb = Vb::Form(
                    vb_form(
                        st,
                        tsc_hz,
                        scratch,
                        true,
                        w.dir.as_str(),
                        32,
                        0,
                        ex.vhd_slot.unwrap_or(0),
                    ),
                    shell::toolwin::Txt::new(),
                );
            }
            // F4 = 지금 폴더를 다시 읽기 (고른 줄은 이름으로 다시 찾음)
            K_F4 if plain || w.in_vols => {
                if !w.in_vols {
                    let mut keep = [0u8; io_svc::PATH_MAX];
                    let n = item.map_or(0, |i| {
                        let s = w.l.name(i).as_bytes();
                        let n = s.len().min(keep.len());
                        keep[..n].copy_from_slice(&s[..n]);
                        n
                    });
                    let name = core::str::from_utf8(&keep[..n]).unwrap_or("");
                    let (dir, top) = (w.dir, w.top);
                    picklist::forget(st, &mut pers.dirs, dir.as_str());
                    open_dir(
                        st,
                        &mut pers.dirs,
                        kind,
                        dir.as_str(),
                        &mut w,
                        Land::Name(Txt::from(name), top),
                        Miss::Error,
                    );
                    scan = TypeScan::new();
                }
            }
            // F3 = 롬 종류(매퍼) 풀다운, F5 = 자동 판별로 되돌림 (9.0.23 `rt_dd_open`·F5). 카트리지 롬 파일만
            shell::typepick::K_F3 | shell::typepick::K_F5
                if plain && matches!(kind, Kind::Rom(_)) =>
            {
                // 묶음 파일(zip …)도 안의 롬이 하나면 고른다 (9.0.23 `probe_type`)
                let Some(i) = item.filter(|&i| !w.l.item(i).dir) else {
                    continue;
                };
                let size = w.l.item(i).size;
                let zip = menu::is_zip(w.l.name(i));
                let mut full = [0u8; io_svc::PATH_MAX];
                let Some(n) = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax) else {
                    continue;
                };
                let p = core::str::from_utf8(&full[..n]).unwrap_or("");
                if pressed == shell::typepick::K_F5 {
                    ut.clear(p);
                } else {
                    // 처음 고를 종류: 이미 고른 것, 없으면 서명으로 추정한 것 (9.0.23 `probe_type` → `guess`)
                    let mut cur = ut.get(p);
                    let rom = if zip {
                        // 롬이 둘 이상인 묶음은 안에서 고르므로 종류를 바꾸지 않는다
                        match crate::arcio::peek_rom(
                            t,
                            &mut pers.arc,
                            st,
                            tsc_hz,
                            scratch,
                            p,
                            size as usize,
                            cart_buf,
                        ) {
                            Some(n) => Some(n),
                            None => continue,
                        }
                    } else {
                        (cur.is_none()
                            && size > 0
                            && size as usize <= cart_buf.len()
                            && read_file(st, tsc_hz, p, size as usize, scratch, cart_buf))
                        .then_some(size as usize)
                    };
                    if cur.is_none()
                        && let Some(n) = rom
                    {
                        cur = match msx_core::cart::guess(&cart_buf[..n]) {
                            msx_core::cart::Guess::Known(m) => Some(m),
                            msx_core::cart::Guess::NotYet(_) => None,
                        };
                    }
                    let sc = ui.scale();
                    let pane = core::cell::RefCell::new(&mut info);
                    let under = |cv: &mut Canvas<'_>, st: &dyn Vol| {
                        paint_picker(cv, st, sc, &w, &ut, kind, dd, &vb, "", pt, behind, &scan, None, &mut pane.borrow_mut());
                    };
                    let chosen = type_dialog(
                        t,
                        ui,
                        st,
                        &mut prev,
                        &mut ex.hot,
                        &mut tick,
                        cur.unwrap_or(msx_core::cart::Mapper::Plain),
                        false,
                        geo.anchor,
                        &under,
                    );
                    if let Some(m) = chosen {
                        ut.set(p, m);
                    }
                    ui.ptr.map(core::cell::Cell::take); // 풀다운 위에서 쌓인 마우스는 버림
                }
            }
            K_ENTER if w.in_vols => {
                if let Some(i) = item {
                    w.pick_drive(st, &mut pers.dirs, kind, i);
                    scan.clear();
                }
            }
            K_ENTER if w.rows.get(w.sel) == Some(browse::Row::Up) => {
                w.go_up(st, &mut pers.dirs, kind);
                scan.clear();
            }
            K_ENTER
                if item.is_some_and(|i| {
                    !w.l.item(i).dir && (w.av.is_some() || menu::is_zip(w.l.name(i)))
                }) =>
            {
                // 묶음(zip·7z·lzh·lha·pma·lzs·arj, `crate::arcio`): 고를 것이 둘 이상이면 안으로 들어가 고르고(9.0.23 `zin_enter`), 하나면 그것을 메모리로 풀어 연다.
                // 바뀐 내용은 묶음에 저장하지 않는다
                let Some(i) = item else { continue };
                // 목록이 오는 중이었으면 그만 받는다 (묶음 안 목록이 같은 자리를 쓴다)
                let cut = w
                    .pend
                    .take()
                    .map(|_| Txt::<{ io_svc::NAME_BYTES }>::from(w.l.name(i)));
                let mut got = match w.av.as_ref() {
                    Some(v) => crate::arcio::on_member(
                        t,
                        &mut pers.arc,
                        v,
                        i,
                        kind.arc_key(),
                        &w.l,
                        cart_buf,
                        path_out,
                        ex,
                    ),
                    None => {
                        let mut full = [0u8; io_svc::PATH_MAX];
                        let Some(n) = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax)
                        else {
                            continue;
                        };
                        let size = w.l.item(i).size as usize;
                        let back = (w.sel, w.top);
                        crate::arcio::on_file(
                            t,
                            &mut pers.arc,
                            st,
                            tsc_hz,
                            scratch,
                            core::str::from_utf8(&full[..n]).unwrap_or(""),
                            size,
                            kind,
                            back,
                            &mut w.l,
                            cart_buf,
                            path_out,
                            ex,
                        )
                    }
                };
                crate::bootlog::diag_note(format_args!(
                    "picker: archive \"{}\" {}",
                    w.l.name(i),
                    if got.is_some() { "ok" } else { "NOT opened" }
                ));
                // F3 으로 고른 종류는 묶음 파일 경로로 기억한다
                if let Some(crate::arcio::Got::Pick(Pick::Cart {
                    path_len, forced, ..
                })) = got.as_mut()
                {
                    *forced = ut.get(core::str::from_utf8(&path_out[..*path_len]).unwrap_or(""));
                }
                match got {
                    Some(crate::arcio::Got::Pick(p)) => break 'win Some(p),
                    // 드라이브 B·카세트는 고른 것을 `ex` 에 두고 닫는다, 하드는 `Pick::Hard`
                    Some(crate::arcio::Got::Noted(k)) => {
                        break 'win (k == K_H).then_some(Pick::Hard);
                    }
                    Some(crate::arcio::Got::View(v)) => {
                        w.av = Some(v);
                        w.rows.build(&w.l, kind, true, true);
                        (w.sel, w.top) = (1, 0);
                    }
                    None => {
                        // 못 열었고 목록을 받다 말았으면 다시 받는다
                        if let Some(name) = cut {
                            let (dir, top) = (w.dir, w.top);
                            open_dir(
                                st,
                                &mut pers.dirs,
                                kind,
                                dir.as_str(),
                                &mut w,
                                Land::Name(name, top),
                                Miss::Error,
                            );
                        }
                    }
                }
            }
            K_ENTER => {
                let Some(i) = item else { continue };
                let (is_dir, size) = (w.l.item(i).dir, w.l.item(i).size);
                // 새 경로 = 현재 폴더 + "/" + 이름
                let mut full = [0u8; io_svc::PATH_MAX];
                let Some(n) = menu::join_max(w.dir.as_str(), w.l.name(i), &mut full, pmax) else {
                    note.push(shell::browse_ui::pick(
                        "경로가 너무 깁니다",
                        "Path is too long",
                        "パスが長すぎます",
                    ));
                    continue;
                };
                let p = core::str::from_utf8(&full[..n]).unwrap_or("");
                // 가상 하드 폴더 창: 폴더 목록만 보임 — 하드 폴더(X86MSX.VHD 가 든 폴더)에서 Enter 는 안을 보지 않고 바로 그 폴더를 연결하고,
                // 하드 폴더가 아닌 폴더에서 Enter 는 안으로 들어가지 않고 가상 하드 추가("이 폴더를 하드 폴더로 만들까요?")
                let vhd_hit = if is_dir && matches!(kind, Kind::Vhd(_)) {
                    let mut cb = [0u8; io_svc::PATH_MAX];
                    menu::join_max(p, msx_core::vhd::VHD_CFG, &mut cb, pmax).and_then(|cn| {
                        let cp = core::str::from_utf8(&cb[..cn]).unwrap_or("");
                        let csize = st.size(tsc_hz, cp, scratch)?;
                        let cl = read_cfg(st, tsc_hz, cp, csize, scratch, &mut ex.cfg_v)?;
                        Some((cn, cb, cl))
                    })
                } else {
                    None
                };
                if let Some((cn, cb, cl)) = vhd_hit {
                    // 하드 폴더(이미 가상 하드): Enter 는 바로 그 폴더를 마운트한다 (설정 파일 경로를 고른 것으로 넘김)
                    ex.path_v[..cn].copy_from_slice(&cb[..cn]);
                    ex.vhd = Some(cn);
                    ex.vol_v = st.vol_cur();
                    ex.cfg_len = cl;
                    break 'win Some(Pick::Hard);
                } else if is_dir && matches!(kind, Kind::Vhd(_)) {
                    vb = Vb::Ask(shell::vhdform::Ask::new(), shell::toolwin::Txt::from(p));
                } else if is_dir {
                    let back = Miss::Back(w.dir, w.sel, w.top);
                    open_dir(st, &mut pers.dirs, kind, p, &mut w, Land::At(0, 0), back);
                    scan.clear();
                } else if menu::is_vhd_cfg(w.l.name(i)) {
                    // 가상 하드 폴더(X86MSX.VHD): 그 폴더를 가상 하드로 연결 (9.0.23 vhd_cfg_read: 설정 파일을 못 읽거나 127 바이트보다 크면 하드 폴더가 아니므로 고르지 않음)
                    if let Some(cl) = read_cfg(st, tsc_hz, p, size, scratch, &mut ex.cfg_v) {
                        ex.path_v[..n].copy_from_slice(&full[..n]);
                        ex.vhd = Some(n);
                        ex.vol_v = st.vol_cur();
                        ex.cfg_len = cl;
                        break 'win Some(Pick::Hard);
                    }
                } else if matches!(kind, Kind::Hard(_)) {
                    if size >= 512 {
                        ex.path_h[..n].copy_from_slice(&full[..n]);
                        ex.hard = Some((n, size));
                        ex.hard_mem = None;
                        break 'win Some(Pick::Hard);
                    }
                } else if kind == Kind::Tape {
                    // 카세트 테이프(.cas): 녹음용 여유 64 KiB 를 덧붙여 읽는다 (녹음은 메모리에만, USB 에는 안 씀)
                    if size > 0
                        && size as usize <= TAPE_FILE_MAX
                        && let Some(buf) =
                            hal::uefi::alloc_pages(t, size as usize + TAPE_SPARE, false)
                        && read_file(st, tsc_hz, p, size as usize, scratch, buf)
                    {
                        ex.path_t[..n].copy_from_slice(&full[..n]);
                        ex.tape = Some(DiskImg {
                            path_len: n,
                            size: size as usize,
                            buf,
                        });
                        break 'win None;
                    }
                } else if let Kind::Disk(d) = kind {
                    // 디스크 이미지: 따로 메모리를 잡아 읽는다
                    if menu::disk_file_fits(size)
                        && let Some(buf) = hal::uefi::alloc_pages(t, size as usize, false)
                        && read_file(st, tsc_hz, p, size as usize, scratch, buf)
                    {
                        if d == 1 {
                            ex.path_b[..n].copy_from_slice(&full[..n]);
                            ex.disk_b = Some(DiskImg {
                                path_len: n,
                                size: size as usize,
                                buf,
                            });
                            break 'win None;
                        }
                        path_out[..n].copy_from_slice(&full[..n]);
                        break 'win Some(Pick::Disk {
                            path_len: n,
                            size: size as usize,
                            buf,
                        });
                    }
                } else if size as usize <= cart_buf.len()
                    && size > 0
                    && read_file(st, tsc_hz, p, size as usize, scratch, cart_buf)
                {
                    let sz = size as usize;
                    let mut forced = ut.get(p);
                    // 9.0.23 fe.c:5057: 탐색기에서 고른 롬이 DB 에도 사용자 DB 에도 없고 32 KiB 보다 크면(매퍼가 뜻이 있음) 종류를 묻고, 고른 종류를 기억해 둔다 (Esc = 꽂지 않음)
                    if forced.is_none()
                        && ex.ask
                        && !from_recent
                        && !msx_core::vhd::is_nextor_rom(&cart_buf[..sz])
                    {
                        let ldb = *ex
                            .dbs
                            .get_or_insert_with(|| crate::cartio::load_dbs(t, st, tsc_hz));
                        let ch =
                            shell::cartdb::choose(&ldb.dbs(), ldb.usr, p, &cart_buf[..sz], false);
                        if shell::cartdb::must_ask(&ch, ldb.dbs().is_empty(), &cart_buf[..sz]) {
                            let sc = ui.scale();
                            let pane = core::cell::RefCell::new(&mut info);
                            let under = |cv: &mut Canvas<'_>, st: &dyn Vol| {
                                paint_picker(
                                    cv, st, sc, &w, &ut, kind, dd, &vb, "", pt, behind, &scan, None,
                                    &mut pane.borrow_mut(),
                                );
                            };
                            match type_dialog(
                                t,
                                ui,
                                st,
                                &mut prev,
                                &mut ex.hot,
                                &mut tick,
                                ch.mapper.unwrap_or(msx_core::cart::Mapper::Plain),
                                true,
                                geo.anchor,
                                &under,
                            ) {
                                Some(m) => {
                                    usr_remember(
                                        t,
                                        st,
                                        tsc_hz,
                                        scratch,
                                        ex,
                                        &ch.hex,
                                        m,
                                        w.l.name(i),
                                    );
                                    forced = Some(m);
                                }
                                None => continue,
                            }
                        }
                    }
                    path_out[..n].copy_from_slice(&full[..n]);
                    break 'win Some(Pick::Cart {
                        path_len: n,
                        size: sz,
                        forced,
                    });
                }
            }
            k => {
                // 글자·숫자: 2초 안에 이어 치면 그 글자들로 시작하는 이름으로(a → ab → abc …), 한 글자면 그 글자로 시작하는 다음 이름 (9.0.23 `browser_key` default)
                // 가상 하드 창에는 글자로 옮겨 가기가 없다
                if let Some(c) =
                    browse::key_char(k, false).filter(|_| !matches!(kind, Kind::Vhd(_)))
                {
                    if let Some(r) =
                        w.rows
                            .jump_typed(&w.l, w.sel, &mut typed, c, busy_at, tsc_hz * 2)
                    {
                        w.sel = r;
                    }
                } else {
                    typed.clear();
                }
            }
        }
    };
    if let Some(m) = mid {
        (ex.mid_list, ex.mid_playing) = (Some(m.list), m.playing); // 연주 목록(과 빠진 곡에 맞춘 지금 곡 번호)은 부르는 쪽에 돌려준다
    }
    // 카트리지를 골랐으면 롬 DB 를 창을 닫기 전에 읽어 둔다: 여기서는 USB 를 기다려도 MSX 가 돈다 (닫은 뒤에 읽으면 멈춤 — 묶음에서 고른 경우가 그랬음)
    if matches!(picked, Some(Pick::Cart { .. })) {
        ex.dbs
            .get_or_insert_with(|| crate::cartio::load_dbs(t, st, tsc_hz));
    }
    if !from_recent && !w.in_vols {
        // 목록이 오기 전에 닫았으면 고르려던 이름을 그대로 기억
        let (name, top) = match w
            .pend
            .as_ref()
            .filter(|p| !p.moved && p.sel == w.sel)
            .map(|p| &p.land)
        {
            Some(Land::Name(n, top)) => (n.as_str(), *top),
            Some(_) => ("", 0),
            None => (
                w.item()
                    .filter(|_| w.av.is_none())
                    .map_or("", |i| w.l.name(i)),
                w.top,
            ),
        };
        pers.places
            .remember(kind, st.vol_cur(), w.dir.as_str(), name, top);
    }
    save_types(st, tsc_hz, scratch, &mut pers.types);
    pers.big = w.l.take_big().zip(w.rows.take_big());
    info.stop();
    pers.info = info;
    if st.storage().is_some() {
        st.vol_select(0); // 경로 머리(`2:`)가 드라이브를 말해 주므로 창 밖에서는 늘 부팅 USB
    }
    picked
}

/// 매퍼·구분 칸 글: 디스크는 크기로, 32 KiB 이하 롬은 "ROM" (그보다 큰 롬은 파일을 읽어야 알 수 있어 비워 둠)
fn kind_label(kind: Kind, name: &str, size: u64) -> &'static str {
    match kind {
        Kind::Disk(_) if !menu::is_zip(name) => match size {
            368_640 => "1DD 360K",
            737_280 => "2DD 720K",
            1_474_560 => "1.44M",
            327_680 => "320K",
            184_320 => "180K",
            163_840 => "160K",
            0 => "",
            _ => "DSK",
        },
        Kind::Rom(_) if !menu::is_zip(name) && size > 0 && size <= 32_768 => "ROM",
        _ => "",
    }
}

/// 메인 고리가 쥔 저장용 자리 (예전엔 메인 코어 전용 정적 칸 `INI_OUT`·`SC_OUT`·`ENVS`·`ARC` 였음 — 구조조정 P4 단계 5): 설정 글 칸, 단축키 글 칸,
/// 기종별 설정 기록(9.0.23 `envs_all` — 설정 파일의 `Env<n>`·`EnvV<n>`·`Cmos<n>`·`Rs2…`), 묶음 파일 작업 자리.
/// 부팅 때 한 번 만들어 `main_loop` 이 갖고 저장·고르기 함수에 `&mut` 로 넘긴다.
pub struct Persist {
    /// 고르기 창의 화면 도움말 앞 그림 (처음 쓸 때 잡음)
    help_save: &'static mut [u32],
    /// 기종별 설정 기록. 부팅 때 설정 파일에서 읽고, 저장 앞에 지금 기종의 환경을 적는다([`shell::envrec::EnvStore::save_current`])
    pub envs: &'static mut shell::envrec::EnvStore,
    /// 파일 고르기 창의 마지막 폴더·고른 항목 (설정 파일 `RomDir`·`DiskDir`·`TapeDir`·`VhdDirPos` …)
    pub places: shell::browse::Memory,
    /// 설정 파일에 쓸 글 (`settings::WRITE_MAX` — 스택이 아니라 따로 잡은 페이지)
    ini: &'static mut [u8],
    /// 읽은 파일에서 R 이 모르는 줄([`settings::keep_lines`]) — 저장할 때 뒤에 붙임
    pub keep: &'static mut [u8],
    pub keep_len: usize,
    /// 루트에 저장한 뒤 [`settings::OLD_R_MARK`] 를 앞에 붙여 다시 쓸 예전 R 파일 글 (`old[..old_len]`, 0 = 할 일 없음)
    old: &'static mut [u8],
    old_len: usize,
    /// 설정 파일 쓰기를 한 번이라도 걸었다 (창의 "저장" 포함) — 자동 저장이 "파일과 같음" 판단을 새로 하게 (2026-12-28)
    pub wrote: bool,
    /// 있는 설정 파일을 못 읽었음 — 덮어쓰면 그 설정을 잃으므로 이번에는 저장하지 않음
    pub no_save: bool,
    /// 단축키 글 파일 글 (`shortcuts::FILE_TEXT_MAX`)
    sc: &'static mut [u8],
    /// 묶음 파일(zip·7z·…) 열기 작업 자리 (처음 묶음을 열 때 잡음)
    pub arc: crate::arcio::ArcSlot,
    /// 파일 고르기 창이 알아낸 ROMtype (Databases/ROMTYPE.TXT)
    pub types: shell::typecache::Store,
    /// MIDI 파일 고르기 창이 알아낸 곡 종류 (경로·크기별, 메모리에만 — 폴더를 다시 열면 읽지 않고 채움)
    mtypes: shell::miditype::Memo,
    /// 파일 고르기 창의 폴더 목록 기억
    dirs: Cache,
    /// 파일 고르기 창의 큰 목록 자리 (창이 빌려 갔다가 돌려줌)
    big: Option<(menu::BigList, &'static mut [u16])>,
    /// 탐색기 창 그림 층 (화면 크기, 처음 그릴 때 잡음)
    layer: Option<&'static mut [u32]>,
    /// 파일 고르기 창의 정보 칸 (창이 빌려 갔다가 돌려줌)
    info: crate::infopane::InfoPane,
}

/// 목록 [`menu::BIG_ENTRIES`] 개 자리. 못 잡으면 `None` (고르기 창은 작은 자리로)
fn big_list(t: &BspToken) -> Option<(menu::BigList, &'static mut [u16])> {
    use hal::place::zeroed_slice;
    let n = menu::BIG_ENTRIES;
    let off = zeroed_slice::<u32>(hal::uefi::alloc_pages(t, n * 4, false)?, n)?;
    let meta = zeroed_slice::<u32>(hal::uefi::alloc_pages(t, n * 4, false)?, n)?;
    let size = zeroed_slice::<u64>(hal::uefi::alloc_pages(t, n * 8, false)?, n)?;
    let names = zeroed_slice::<u8>(
        hal::uefi::alloc_pages(t, menu::BIG_NAMES, false)?,
        menu::BIG_NAMES,
    )?;
    let idx = zeroed_slice::<u16>(hal::uefi::alloc_pages(t, n * 2, false)?, n)?;
    Some((
        menu::BigList {
            off,
            meta,
            size,
            names,
        },
        idx,
    ))
}

impl Persist {
    /// 탐색기 창 그림 층 (`n` 화소). 처음이면 잡고, 못 잡으면 `None` (그때는 예전처럼 뒤 버퍼에 바로 그림)
    fn layer(&mut self, t: &BspToken, n: usize) -> Option<&mut [u32]> {
        if self.layer.as_ref().is_none_or(|l| l.len() < n) {
            self.layer = hal::uefi::alloc_u32(t, n, false);
        }
        self.layer.as_deref_mut().map(|l| &mut l[..n])
    }

    /// 이미 그려 둔 창 그림 층
    fn layer_ready(&self) -> Option<&[u32]> {
        self.layer.as_deref()
    }

    /// 페이지를 잡아 만든다. 못 잡으면 `None`
    pub fn new(t: &BspToken) -> Option<Self> {
        let envs = {
            let b =
                hal::uefi::alloc_pages(t, core::mem::size_of::<shell::envrec::EnvStore>(), false)?;
            hal::place::place(b, shell::envrec::EnvStore::new()).ok()?
        };
        let ini = hal::place::zeroed_slice::<u8>(
            hal::uefi::alloc_pages(t, settings::WRITE_MAX, false)?,
            settings::WRITE_MAX,
        )?;
        let sc = hal::place::zeroed_slice::<u8>(
            hal::uefi::alloc_pages(t, shell::shortcuts::FILE_TEXT_MAX, false)?,
            shell::shortcuts::FILE_TEXT_MAX,
        )?;
        let keep = hal::place::zeroed_slice::<u8>(
            hal::uefi::alloc_pages(t, settings::FILE_SIZE, false)?,
            settings::FILE_SIZE,
        )?;
        let old_cap = settings::FILE_SIZE + settings::OLD_R_MARK.len();
        let old =
            hal::place::zeroed_slice::<u8>(hal::uefi::alloc_pages(t, old_cap, false)?, old_cap)?;
        Some(Self {
            help_save: &mut [],
            envs,
            places: shell::browse::Memory::with_homes(),
            ini,
            sc,
            keep,
            keep_len: 0,
            old,
            old_len: 0,
            wrote: false,
            no_save: false,
            arc: crate::arcio::ArcSlot::new(),
            types: shell::typecache::Store::new(hal::place::zeroed_slice::<u8>(
                hal::uefi::alloc_pages(t, shell::typecache::CAP, false)?,
                shell::typecache::CAP,
            )?),
            mtypes: shell::miditype::Memo::new(),
            big: big_list(t),
            layer: None,
            info: crate::infopane::InfoPane::new(),
            dirs: Cache::new(hal::place::zeroed_slice::<u8>(
                hal::uefi::alloc_pages(t, shell::dircache::CAP, false)?,
                shell::dircache::CAP,
            )?),
        })
    }

    /// 설정 글을 만든다. 글이 칸보다 크면 `None`
    pub fn settings_text<R>(&mut self, s: &Settings, f: impl FnOnce(&[u8]) -> R) -> Option<R> {
        let n = self.make_text(s)?;
        Some(f(&self.ini[..n]))
    }

    fn make_text(&mut self, s: &Settings) -> Option<usize> {
        let n = s.write_with(Some(&*self.envs), &mut *self.ini)?;
        let mut n = n;
        let ini = &mut *self.ini;
        self.places.lines(|k, v| {
            for part in [
                k.as_bytes(),
                b"=",
                v.as_bytes(),
                b"
",
            ] {
                ini.get_mut(n..n + part.len())?.copy_from_slice(part);
                n += part.len();
            }
            Some(())
        })?;
        let e = n + self.keep_len;
        self.ini
            .get_mut(n..e)?
            .copy_from_slice(&self.keep[..self.keep_len]);
        Some(e)
    }

    /// 예전 R 설정 파일 글을 맡아 둔다 (표식을 앞에 붙여)
    pub fn set_old(&mut self, text: &[u8]) {
        let m = settings::OLD_R_MARK;
        let e = m.len() + text.len();
        if e <= self.old.len() {
            self.old[..m.len()].copy_from_slice(m);
            self.old[m.len()..e].copy_from_slice(text);
            self.old_len = e;
        }
    }

    /// 단축키 표의 글 파일 글(`Keyboard Config\X86MSX.shortcuts`)의 합 (9.0.23 `sc_sum(sc_file_text)` — 켤 때 글 파일을 읽었으면 "읽은 그대로면 다시 쓰지 않음" 기준)
    pub fn sc_file_sum(&mut self, sc: &shell::shortcuts::Shortcuts) -> u32 {
        sc.file_text(&mut *self.sc)
            .map_or(0, |n| shell::shortcuts::text_sum(&self.sc[..n]))
    }

    /// 설정을 저장할 때 단축키 글 파일도 쓴다 (9.0.23 `settings_flush` 의 `sc_file_save`): 글의 합이 `last`(마지막으로 쓴·읽은 글)와 같으면 안 쓰고(`None`),
    /// 다르면 `Keyboard Config\X86MSX.shortcuts` 를 만들거나 덮어쓰고(폴더도 없으면 만듦) 성공했을 때만 `last` 를 새 합으로 (실패하면 다음 저장 때 다시)
    pub fn save_sc_file(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        sc: &shell::shortcuts::Shortcuts,
        last: &mut u32,
    ) -> Option<SaveRes> {
        let n = sc.file_text(&mut *self.sc)?;
        let h = shell::shortcuts::text_sum(&self.sc[..n]);
        if h == *last {
            return None;
        }
        let r = st.save(tsc_hz, shell::shortcuts::SAVE_PATH, &self.sc[..n], scratch);
        if r.fail().is_none() {
            *last = h;
        }
        Some(r)
    }

    /// 설정을 USB 루트의 `x86msx.ini`(64 KiB 고정 크기)에 저장한다(옵트인 — 설정 창·믹서 창에서 "설정 저장"을 고를 때만).
    /// 결과 글을 돌려준다.
    pub fn save_settings(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        s: &Settings,
    ) -> &'static str {
        match self.save_settings_res(st, tsc_hz, scratch, s) {
            None => tr(S::SaveFailTooBig),
            Some(r) => r.text(),
        }
    }

    /// 설정 파일 말고도 써야 할 것이 있는가 (단축키 글 파일이 바뀜·예전 설정 파일의 표식) — 드문 일이라 기다리는 저장으로 함
    pub fn save_needs_wait(&mut self, sc: &shell::shortcuts::Shortcuts, last: u32) -> bool {
        self.no_save
            || self.old_len > 0
            || sc
                .file_text(&mut *self.sc)
                .is_some_and(|n| shell::shortcuts::text_sum(&self.sc[..n]) != last)
    }

    /// 설정 파일 하나만 쓰면 되는가 (그러면 [`Persist::save_settings_post`] 로 걸어만 둘 수 있다)
    pub fn can_post(&self) -> bool {
        !self.no_save && self.old_len == 0
    }

    /// 설정 파일 쓰기를 **걸어만 두고** 돌아온다 (넘겨받은 USB — 자동 저장이 기계를 세우지 않게). 결과는 `doneroute::set_take`.
    /// 글이 너무 크면 `None`, 걸지 못했으면 `Some(Err(까닭))`
    pub fn save_settings_post(
        &mut self,
        st: &mut Storage,
        s: &Settings,
    ) -> Option<Result<(), SaveRes>> {
        const _: () = assert!(settings::FILE_SIZE <= CH);
        let n = self.make_text(s)?;
        self.wrote = true;
        if !settings::pad_file(self.ini, n) {
            return None;
        }
        if !st.stick_present() {
            return Some(Err(SaveRes::Usb));
        }
        io_boot::allow_writes();
        Some(
            match st
                .client()
                .save(SET_TAG, settings::PATH, &self.ini[..settings::FILE_SIZE])
            {
                Ok(()) => {
                    set_begin();
                    Ok(())
                }
                Err(PostError::TooBig) => Err(SaveRes::Path),
                Err(PostError::Busy) => Err(SaveRes::Busy),
            },
        )
    }

    /// `save_settings` 와 같고 결과를 [`SaveRes`] 로 (자동 저장이 실패를 알림 띠로 띄울 때). 글이 너무 크면 `None`
    pub fn save_settings_res(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        scratch: &mut [u8],
        s: &Settings,
    ) -> Option<SaveRes> {
        if self.no_save {
            return Some(SaveRes::Fail);
        }
        let n = self.make_text(s)?;
        self.wrote = true;
        if !settings::pad_file(self.ini, n) {
            return None;
        }
        let r = st.save(
            tsc_hz,
            settings::PATH,
            &self.ini[..settings::FILE_SIZE],
            scratch,
        );
        // 루트에 옮겨 적은 뒤에만 예전 R 파일에 표식 (실패하면 다음 저장 때 다시)
        if r.fail().is_none()
            && self.old_len > 0
            && st
                .save(
                    tsc_hz,
                    settings::OLD_R_PATH,
                    &self.old[..self.old_len],
                    scratch,
                )
                .fail()
                .is_none()
        {
            self.old_len = 0;
        }
        Some(r)
    }
}

/// 작은 파일(≤ 64 KiB)을 통째로 저장하고 기다린다 — 설정·진단·프린터 출력 등. 옵트인 없이 기본 동작. 결과 글.
/// 디스크·하드 이미지 제자리 쓰기도 넘겨받은 USB 면 늘 한다(DiskSync·HardDisk 의 write_ok).
/// (지금은 시험판의 진단 저장만 부른다 — 제품판에서는 쓰이지 않음)
#[allow(dead_code)]
pub fn save_small(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    path: &str,
    data: &[u8],
) -> &'static str {
    st.save(tsc_hz, path, data, scratch).text()
}

/// 넘겨받은 USB 에서 파일 하나를 통째로 `dst` 앞에 읽고 크기를 돌려준다(기종을 메뉴에서 바꿨을 때 기종 파일 읽기).
/// 경로는 펌웨어 꼴(`\Machines\x\config.ini`)도 받는다. 없거나 비었거나 `dst` 보다 크면 `None`.
pub fn read_path(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    path: &str,
    dst: &mut [u8],
) -> Option<usize> {
    read_path_any(st, tsc_hz, scratch, path, dst, false)
}

/// [`read_path`] 와 같되 파일이 `dst` 보다 크면 앞 `dst.len()` 바이트만 읽는다 (9.0.23 `plat_read`: `min(파일 크기, max)` 를 읽고 성공).
/// 읽은 바이트 수. 없거나 비었으면 `None`.
pub fn read_path_head(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    path: &str,
    dst: &mut [u8],
) -> Option<usize> {
    read_path_any(st, tsc_hz, scratch, path, dst, true)
}

fn read_path_any(
    st: &mut dyn Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    path: &str,
    dst: &mut [u8],
    head: bool,
) -> Option<usize> {
    let mut b = [0u8; io_svc::PATH_MAX];
    let mut n = 0usize;
    for &c in path.trim_start_matches(['\\', '/']).as_bytes() {
        *b.get_mut(n)? = if c == b'\\' { b'/' } else { c };
        n += 1;
    }
    let p = core::str::from_utf8(&b[..n]).ok()?;
    let sz = st.size(tsc_hz, p, scratch)?;
    if sz == 0 || (!head && sz > dst.len() as u64) {
        return None;
    }
    let size = sz.min(dst.len() as u64) as usize;
    read_file(st, tsc_hz, p, size, scratch, dst).then_some(size)
}

/// 넘겨받은 USB(또는 펌웨어 볼륨)를 `midiload::Src` 로: 한 번에 64 KiB(`CH`) 조각씩 읽는다 — 롬·SoundFont 읽기를 여러 프레임에 나누려고
pub struct VolSrc<'a> {
    st: &'a mut dyn Vol,
    tsc_hz: u64,
    scratch: &'a mut [u8],
}

impl<'a> VolSrc<'a> {
    /// `scratch` 는 `CH` 바이트 이상
    pub fn new(st: &'a mut dyn Vol, tsc_hz: u64, scratch: &'a mut [u8]) -> Self {
        Self {
            st,
            tsc_hz,
            scratch,
        }
    }
}

/// 펌웨어 꼴 경로(``)를 서비스 꼴(`a/b`)로
pub fn svc_path<'b>(path: &str, b: &'b mut [u8; io_svc::PATH_MAX]) -> Option<&'b str> {
    let mut n = 0usize;
    for &c in path.trim_start_matches(['\\', '/']).as_bytes() {
        *b.get_mut(n)? = if c == b'\\' { b'/' } else { c };
        n += 1;
    }
    core::str::from_utf8(&b[..n]).ok()
}

impl shell::midiload::Src for VolSrc<'_> {
    fn size(&mut self, path: &str) -> Option<usize> {
        size_path(self.st, self.tsc_hz, self.scratch, path).map(|s| s as usize)
    }

    fn read(&mut self, path: &str, off: usize, dst: &mut [u8]) -> Option<usize> {
        let mut b = [0u8; io_svc::PATH_MAX];
        let p = svc_path(path, &mut b)?;
        let want = CH.min(dst.len().checked_sub(off)?);
        let got = self.st.read(
            self.tsc_hz,
            100 + (off / CH) as u32,
            p,
            off as u64,
            want,
            self.scratch,
        )?;
        if got == 0 || got > want || got > self.scratch.len() {
            return None;
        }
        dst[off..off + got].copy_from_slice(&self.scratch[..got]);
        Some(got)
    }
}

/// 넘겨받은 USB(또는 펌웨어 볼륨)를 `romsets::RomIo` 로: MIDI 탭 롬 풀다운이 `MidiSound` 아래 폴더 목록과 작은 롬 파일을 볼 때 (`scratch` 는 `CH` 바이트 이상)
pub struct VolRoms<'a> {
    st: &'a mut dyn Vol,
    tsc_hz: u64,
    scratch: &'a mut [u8],
}

impl<'a> VolRoms<'a> {
    pub fn new(st: &'a mut dyn Vol, tsc_hz: u64, scratch: &'a mut [u8]) -> Self {
        Self {
            st,
            tsc_hz,
            scratch,
        }
    }

    /// 폴더 하나의 파일 목록 (이름·크기), 폴더는 건너뜀
    fn each(&mut self, dir: &str, f: &mut dyn FnMut(&str, usize)) {
        if let Some(used) = self.st.list(self.tsc_hz, dir, self.scratch) {
            for e in io_svc::dirent::entries(&self.scratch[..used.min(self.scratch.len())]) {
                if matches!(e.kind, io_svc::dirent::Kind::File) {
                    f(e.name, e.size as usize);
                }
            }
        }
    }
}

/// `dir/name` 을 서비스 꼴 경로 칸에 (너무 길면 `None`)
fn join_path<'b>(dir: &str, name: &str, b: &'b mut [u8; io_svc::PATH_MAX]) -> Option<&'b str> {
    let mut n = 0usize;
    for &c in dir.as_bytes().iter().chain(b"/").chain(name.as_bytes()) {
        *b.get_mut(n)? = c;
        n += 1;
    }
    core::str::from_utf8(&b[..n]).ok()
}

impl shell::romsets::RomIo for VolRoms<'_> {
    fn mt32_files(&mut self, f: &mut dyn FnMut(&str, usize)) {
        self.each("MidiSound/MT32", f);
    }

    fn read_mt32(&mut self, name: &str, buf: &mut [u8]) -> Option<usize> {
        let mut b = [0u8; io_svc::PATH_MAX];
        let p = join_path("MidiSound/MT32", name, &mut b)?;
        read_path(self.st, self.tsc_hz, self.scratch, p, buf)
    }

    fn sc55_has(&mut self, name: &str) -> bool {
        let mut b = [0u8; io_svc::PATH_MAX];
        join_path("MidiSound/SC55", name, &mut b)
            .is_some_and(|p| size_path(self.st, self.tsc_hz, self.scratch, p).is_some())
    }

    fn has_in(&mut self, dir: &str, name: &str) -> bool {
        let mut d = [0u8; 32];
        let Some(dir) = shell::romsets::midi_dir(dir, &mut d) else { return false };
        let mut b = [0u8; io_svc::PATH_MAX];
        join_path(dir, name, &mut b).is_some_and(|p| size_path(self.st, self.tsc_hz, self.scratch, p).is_some())
    }

    fn sf_files(&mut self, f: &mut dyn FnMut(&str)) {
        self.each("MidiSound/SoundFont", &mut |nm, _| f(nm));
    }
}

/// `read_path` 와 같은 경로 꼴(펌웨어 꼴 백슬래시 경로도 받음)로 파일 크기를 묻는다. 없거나 비었으면 `None`.
pub fn size_path(st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], path: &str) -> Option<u64> {
    let mut b = [0u8; io_svc::PATH_MAX];
    let mut n = 0usize;
    for &c in path.trim_start_matches(['\\', '/']).as_bytes() {
        *b.get_mut(n)? = if c == b'\\' { b'/' } else { c };
        n += 1;
    }
    let p = core::str::from_utf8(&b[..n]).ok()?;
    file_size(st, tsc_hz, scratch, p).filter(|&s| s > 0)
}

/// 파일 크기 (없으면 `None`)
pub fn file_size(st: &mut dyn Vol, tsc_hz: u64, scratch: &mut [u8], path: &str) -> Option<u64> {
    st.size(tsc_hz, path, scratch)
}

/// 가상 하드 폴더의 설정 파일(`X86MSX.VHD`)을 읽는다 (9.0.23 `vhd_cfg_read`: 127 바이트보다 크거나 못 읽으면 '하드 폴더 아님' = `None`,
/// 빈 파일은 기본값 용량·형식인 하드 폴더 = `Some(0)`). 읽은 바이트 수
fn read_cfg(
    st: &mut dyn Vol,
    tsc_hz: u64,
    path: &str,
    size: u64,
    scratch: &mut [u8],
    dst: &mut [u8; 128],
) -> Option<usize> {
    if size > 127 {
        return None;
    }
    let n = size as usize;
    (n == 0 || read_file(st, tsc_hz, path, n, scratch, &mut dst[..n])).then_some(n)
}

/// 파일을 서비스로 조각(≤ 64 KiB)씩 읽어 `dst` 앞에 담는다.
pub fn read_file(
    st: &mut dyn Vol,
    tsc_hz: u64,
    path: &str,
    size: usize,
    scratch: &mut [u8],
    dst: &mut [u8],
) -> bool {
    read_file_progress(st, tsc_hz, path, size, scratch, dst, &mut |_| {})
}

/// [`read_file`] + 조각을 하나 읽을 때마다 지금까지 읽은 바이트 수를 알린다 (큰 하드디스크 이미지 올리기의 진행 표시)
#[allow(clippy::too_many_arguments)]
pub fn read_file_progress(
    st: &mut dyn Vol,
    tsc_hz: u64,
    path: &str,
    size: usize,
    scratch: &mut [u8],
    dst: &mut [u8],
    progress: &mut dyn FnMut(usize),
) -> bool {
    let mut off = 0usize;
    while off < size {
        let Some(n) = st.read(
            tsc_hz,
            100 + (off / CH) as u32,
            path,
            off as u64,
            CH.min(size - off),
            scratch,
        ) else {
            return false;
        };
        if n == 0 || off + n > dst.len() || n > scratch.len() {
            return false;
        }
        dst[off..off + n].copy_from_slice(&scratch[..n]);
        off += n;
        progress(off);
    }
    true
}

/// SCSI 하드디스크(메모리 이미지)의 바뀐 64 KiB 조각을 USB 의 원래 파일에 제자리로 되돌려 쓴다 (**옵트인** — 부르는 쪽이 `allow_writes` 를 확인).
/// 조각마다 `io` 에서 섹터를 읽어 `chunk` 에 모으고 `write_at` 으로 보낸 뒤 완료를 기다린다(조각당 최대 30 초). 돌려주는 값 = (쓴 섹터, 쓴 조각, 실패한 조각)
#[allow(clippy::too_many_arguments)]
pub fn scsi_write_back(
    st: &mut Storage,
    tsc_hz: u64,
    scratch: &mut [u8],
    chunk: &mut [u8],
    path: &str,
    io: &mut dyn msx_core::ide::SectorIo,
    sectors: u32,
    dirty: &shell::scsihd::Dirty,
) -> (u32, u32, u32) {
    let (mut secs, mut done, mut errs) = (0u32, 0u32, 0u32);
    let cs = shell::scsihd::CHUNK_SECTORS;
    for c in 0..shell::scsihd::MAX_CHUNKS {
        if !dirty.is_set(c) {
            continue;
        }
        let lba0 = c as u32 * cs;
        if lba0 >= sectors {
            continue;
        }
        let n = cs.min(sectors - lba0) as usize;
        let mut ok = chunk.len() >= n * 512;
        for i in 0..n {
            if !ok {
                break;
            }
            let Ok(b) = <&mut [u8; 512]>::try_from(&mut chunk[i * 512..i * 512 + 512]) else {
                ok = false;
                break;
            };
            ok = io.read_raw(lba0 + i as u32, b); // 읽을 때의 옛 이미지 손질은 파일에 남기지 않음 (9.0.23 hd_rd_cb: 파일은 그대로)
        }
        if ok {
            let mut tries = 0u32;
            let tag = fresh_tag(0x500);
            while st
                .client()
                .write_at(tag, path, c as u64 * CH as u64, &chunk[..n * 512])
                .is_err()
            {
                tries += 1;
                if tries > 1_000_000 {
                    ok = false;
                    break;
                }
                core::hint::spin_loop();
            }
            if ok {
                ok = matches!(wait_secs(st, tsc_hz, tag, scratch, 30), Some(d) if d.status == io_svc::status::OK);
            }
        }
        if ok {
            secs += n as u32;
            done += 1;
        } else {
            errs += 1;
        }
    }
    (secs, done, errs)
}

/// 디스크 이미지의 바뀐 곳을 USB 로 되돌려 저장한다(**옵트인** — `X86MSX-R\\DISKWRITE.TXT` 가 있을 때만 쓰며, 이미지 크기는 안 바꾸는 제자리 쓰기).
/// 드라이브 A·B 둘을 한 개체가 맡는다(서비스의 완료 알림이 하나로 섞여 오므로 태그의 비트 20 으로 드라이브를 가린다).
/// 프레임 고리 안에서 기다리지 않는다: 바뀐 범위를 찍는 **순간** `dirty` 를 내리고 64 KiB 조각씩 요청을 넣는다. 그 뒤에 또 쓴 것은 범위 안쪽이라도
/// 다시 `dirty` 가 되어 다음 번에 저장된다. 실패한 범위는 `dirty` 로 되돌려 다시 한다(USB 가 빠졌으면 돌아온 뒤에).
pub struct DiskSync {
    slot: [Slot; 2],
    tag: u32,
    /// 저장에 실패한 요청 수
    pub errors: u32,
    /// 저장한 바이트 수
    pub bytes: u64,
    /// 새 실패를 알려야 함
    tell: bool,
}

struct Slot {
    on: bool,
    path: [u8; io_svc::PATH_MAX],
    plen: usize,
    snap: (u32, u32),
    cursor: u32,
    active: bool,
    inflight: u32,
    next_at: u64,
    /// 이번 되쓰기에 실패한 조각이 있다
    failed: bool,
    /// 앞의 되쓰기가 실패했고 아직 성공하지 못했다 (알림을 되풀이하지 않게)
    failing: bool,
}

impl Slot {
    fn new(path: Option<&str>) -> Self {
        let mut p = [0u8; io_svc::PATH_MAX];
        let n = path.map_or(0, |s| s.len().min(p.len()));
        if let Some(s) = path {
            p[..n].copy_from_slice(&s.as_bytes()[..n]);
        }
        Self {
            on: path.is_some(),
            path: p,
            plen: n,
            snap: (0, 0),
            cursor: 0,
            active: false,
            inflight: 0,
            next_at: 0,
            failed: false,
            failing: false,
        }
    }
}

impl DiskSync {
    /// `a`·`b` = 드라이브 A·B 로 넣은 이미지의 USB 안 경로(없으면 `None`). 묶음(zip·7z…) 안에서 푼 디스크(경로가 묶음 파일)는 되돌려 쓰지 않는다 (9.0.23: zip 에 저장 안 함)
    pub fn new(a: Option<&str>, b: Option<&str>) -> Self {
        let (a, b) = (
            a.filter(|p| !menu::is_zip(p)),
            b.filter(|p| !menu::is_zip(p)),
        );
        Self {
            slot: [Slot::new(a), Slot::new(b)],
            tag: 0,
            errors: 0,
            bytes: 0,
            tell: false,
        }
    }

    /// USB 직접 접근(`usbdirect`)이 기다리다 가로챈 이 동기화의 완료들을 반영한다 (`pump` 가 먼저 부름)
    pub fn apply_stolen(&mut self) {
        use core::sync::atomic::Ordering::Relaxed;
        for (s, d) in self.slot.iter_mut().zip(&crate::usbdirect::STOLEN_DONE) {
            s.inflight = s.inflight.saturating_sub(d.swap(0, Relaxed));
        }
        self.bytes += crate::usbdirect::STOLEN_BYTES.swap(0, Relaxed);
        for (s, e) in self.slot.iter_mut().zip(&crate::usbdirect::STOLEN_ERR) {
            s.failed |= e.swap(0, Relaxed) != 0;
        }
    }

    /// 서비스 완료 통지 하나(이 저장 동기화의 태그 — 비트 30)를 반영한다. 큐는 [`pump`] 가 한 곳에서 비워 태그로 갈라 준다.
    pub fn on_done(&mut self, d: &io_svc::Done) {
        let s = &mut self.slot[((d.tag >> 20) & 1) as usize];
        s.inflight = s.inflight.saturating_sub(1);
        if d.status == io_svc::status::OK {
            self.bytes += d.value;
        } else {
            s.failed = true;
        }
    }

    /// 저장에 실패해 다시 하기로 한 일이 새로 생겼나 (알림 한 번 — 꺼내면 지워짐, 성공할 때까지 되풀이해 알리지 않음)
    pub fn take_fail(&mut self) -> bool {
        core::mem::take(&mut self.tell)
    }

    /// 드라이브 하나의 한 걸음. 저장할 것이 없고 다 끝났으면 `true`.
    fn step(
        &mut self,
        i: usize,
        st: &mut Storage,
        drv: &mut FdcDrive<'_>,
        now: u64,
        tsc_hz: u64,
    ) -> bool {
        let s = &mut self.slot[i];
        if !s.on {
            return true;
        }
        if !s.active {
            if drv.dirty && now >= s.next_at && s.inflight == 0 && st.stick_present() {
                s.snap = (drv.dlo, drv.dhi);
                drv.dirty = false; // 지금부터 쓰는 것은 새로 바뀐 것
                s.failed = false;
                s.cursor = drv.dlo;
                s.active = true;
            } else {
                return !drv.dirty && s.inflight == 0;
            }
        }
        if let Some(data) = drv.data.as_deref() {
            let path = core::str::from_utf8(&s.path[..s.plen]).unwrap_or("");
            while let Some((off, len)) = menu::next_chunk(s.cursor, s.snap.1, CH) {
                let o = off as usize;
                if o + len > data.len() {
                    self.errors += 1;
                    s.cursor = s.snap.1;
                    break;
                }
                let tag = 0x4000_0000 | ((i as u32) << 20) | (self.tag & 0xF_FFFF);
                match st
                    .client()
                    .write_at(tag, path, u64::from(off), &data[o..o + len])
                {
                    Ok(()) => {
                        s.cursor = off + len as u32;
                        s.inflight += 1;
                        self.tag = self.tag.wrapping_add(1);
                    }
                    Err(PostError::Busy) => break, // 다음 프레임에 이어서
                    Err(PostError::TooBig) => {
                        self.errors += 1;
                        s.cursor = s.snap.1;
                    }
                }
            }
        } else {
            s.cursor = s.snap.1; // 그 사이 이미지를 뺐다
        }
        if s.active && s.cursor >= s.snap.1 && s.inflight == 0 {
            if s.failed && drv.data.is_some() {
                drv.mark_changed(s.snap.0, s.snap.1 - s.snap.0); // 못 쓴 범위: 다시 저장할 것으로 되돌린다
                self.tell |= !s.failing;
            }
            s.failing = s.failed;
            s.active = false;
            s.next_at = now + 2 * tsc_hz; // 자주 쓰지 않게 2 초 쉼
        }
        !s.active && !drv.dirty && s.inflight == 0
    }

    /// 한 걸음(프레임마다). 두 드라이브 모두 저장할 것이 없고 다 끝났으면 `true`.
    pub fn tick(
        &mut self,
        st: &mut Storage,
        drvs: &mut [FdcDrive<'_>],
        now: u64,
        tsc_hz: u64,
    ) -> bool {
        let a = self.step(0, st, &mut drvs[0], now, tsc_hz);
        let b = self.step(1, st, &mut drvs[1], now, tsc_hz);
        a && b
    }

    /// 저장할 것이 남았는가(완료를 기다리는 요청 포함)
    fn busy(&self, drvs: &[FdcDrive<'_>]) -> bool {
        self.slot
            .iter()
            .zip(drvs)
            .any(|(s, d)| s.on && (d.dirty || s.active || s.inflight != 0))
    }

    fn restart(&mut self) {
        for s in &mut self.slot {
            s.next_at = 0;
        }
    }
}

/// 하드디스크 캐시 자리(64 KiB × 4 칸 — 스택이 아니라 .bss)
struct MainOnly<T>(UnsafeCell<T>);
// SAFETY: 메인 코어만 만진다(`HardDisk::open` 이 한 번만 빌려 간다).
unsafe impl<T> Sync for MainOnly<T> {}
static HD: MainOnly<HdCache<CH, 4>> = MainOnly(UnsafeCell::new(HdCache::new("")));
/// IDE 슬레이브(9.0.23 `hd2`)의 둘째 캐시 — 꼬리표에 슬레이브 비트가 붙어 마스터 캐시와 완료 큐를 나눠 써도 섞이지 않는다
// 처음 값을 모두 0 으로 두려고 `new("")` (슬레이브 꼬리표 비트는 쓰기 전에 `set_unit(1)` — 2026-12-12, 실행 파일에서 320 KiB 빠짐)
static HD2: MainOnly<HdCache<CH, 4>> = MainOnly(UnsafeCell::new(HdCache::new("")));

/// 기계가 한 프레임 도는 중(`UsbDirect::wait`·`ImgReader`)에 꺼낸 남의 완료를 임자에게 넘기는 쪽 (`shell::doneroute::Sinks`):
/// 플로피 저장 동기화는 `usbdirect::STOLEN_*` 에 세어 두고(`DiskSync::apply_stolen` 이 가져감), 하드 캐시 완료는 위의 정적 캐시 칸에 바로 넣고,
/// 진단·부팅 기록 완료는 [`pump`] 가 받는 것과 같이 처리한다.
pub struct StaticSinks;

impl Sinks for StaticSinks {
    fn floppy(&mut self, drive: u8, d: &io_svc::Done) {
        use crate::usbdirect::{STOLEN_BYTES, STOLEN_DONE, STOLEN_ERR};
        STOLEN_DONE[usize::from(drive & 1)].fetch_add(1, Ordering::Relaxed);
        if d.status == io_svc::status::OK {
            STOLEN_BYTES.fetch_add(d.value, Ordering::Relaxed);
        } else {
            STOLEN_ERR[usize::from(drive & 1)].fetch_add(1, Ordering::Relaxed);
        }
    }
    fn hard(&mut self, unit: u8, d: &io_svc::Done, data: &[u8]) {
        // SAFETY: 메인 코어 한 줄기에서, 기계가 한 프레임 도는 중에만 불린다. 그때 메인의 `HardDisk`(같은 칸을 가진 쪽)는 돌지 않고 불린 곳의 호출 기록에 남아 있지 않다 —
        // 한 줄기 안에서 순서대로만 같은 칸을 만진다 (`UsbDirect` 가 저장소를 쥐는 것과 같은 약속)
        let cache = unsafe { &mut *(if unit == 1 { HD2.0.get() } else { HD.0.get() }) };
        cache.handle_data(d, data);
    }
    fn diag(&mut self, d: &io_svc::Done) {
        DIAG_LAST.store(d.status, Ordering::Relaxed);
        DIAG_BUSY.store(false, Ordering::Relaxed);
    }
    fn rom(&mut self, d: &io_svc::Done, data: &[u8]) {
        crate::romio::deliver(d, data);
    }
    fn pick(&mut self, d: &io_svc::Done, data: &[u8]) {
        pickio::deliver(d, data);
    }
    fn sync(&mut self, d: &io_svc::Done, data: &[u8]) {
        sync_offer(d, data);
    }
    fn direct(&mut self, d: &io_svc::Done, data: &[u8]) {
        crate::usbdirect::ahead_deliver(d, data);
    }
    fn bootlog(&mut self, _d: &io_svc::Done) {
    }
}

/// `ImgReader` 가 완료 자료를 받는 칸 (메인 코어 전용)
static IMG_SCR: MainOnly<[u8; CH]> = MainOnly(UnsafeCell::new([0; CH]));

/// 하드 이미지의 섹터를 **기다려서** 읽는 길 (9.0.23 `hd_rd_cb` — 하드 이미지 안 파일을 영상으로 열 때 `msx_core::mmdisk::DiskHost` 가 씀, `Media::img_io`).
/// 마스터 하드 캐시(`HD`)를 `HardDisk` 와 같이 쓰므로 이미 읽어 둔 블록은 바로 나오고, 없으면 요청을 걸고 완료를 기다린다(최대 2 초, 시간 초과면 읽기 실패 = 오류 9).
/// 기다리는 사이 꺼낸 남의 완료는 [`StaticSinks`] 로 임자에게 넘긴다 (`shell::doneroute::hd_read_blocking`). 쓰기는 안 한다.
pub struct ImgReader {
    st: *mut Storage,
    tsc_hz: u64,
}

static IMG_IO: MainOnly<ImgReader> = MainOnly(UnsafeCell::new(ImgReader {
    st: core::ptr::null_mut(),
    tsc_hz: 0,
}));

/// 하드 이미지 읽는 길을 돌려준다(`Media::img_io` 에 끼움). 저장소 `st` 는 프로그램이 끝날 때까지 안 움직이는 `Option<Storage>` 안을 가리킨다
pub fn img_sectors(st: *mut Storage, tsc_hz: u64) -> &'static mut ImgReader {
    // SAFETY: 메인 코어에서만 부르고, 이 칸은 `Media::img_io` 가 가진 하나뿐이다(끼울 때마다 같은 칸을 다시 받음 — 앞의 참조는 그 자리에서 대체됨)
    let r = unsafe { &mut *IMG_IO.0.get() };
    r.st = st;
    r.tsc_hz = tsc_hz;
    r
}

impl SectorIo for ImgReader {
    fn read(&mut self, lba: u32, buf: &mut [u8; 512]) -> bool {
        if self.st.is_null() {
            return false;
        }
        // SAFETY: `StaticSinks::hard` 와 같은 약속 (메인 코어 한 줄기, 기계가 프레임을 도는 중에만 불림). 저장소도 `UsbDirect` 와 같이 한 줄기에서 순서대로만 쓴다
        let (cache, c, scr) =
            unsafe { (&mut *HD.0.get(), (*self.st).client(), &mut *IMG_SCR.0.get()) };
        let end = hal::time::tsc() + self.tsc_hz * 2;
        msx_core::mmusb::usb_route(msx_core::mmusb::ROUTE_IMG_READ); // 시험판 길 이름표
        let rd = hd_read_blocking(
            cache,
            0,
            c,
            &mut scr[..],
            u64::from(lba) * 512,
            &mut buf[..],
            &mut StaticSinks,
            || hal::time::tsc() > end,
        );
        msx_core::mmusb::usb_route(0);
        match rd {
            Some(Ok(512)) => {
                msx_core::ide::patch_old_image(lba, buf); // 9.0.23 hd_rd_cb
                true
            }
            _ => false,
        }
    }
    fn write(&mut self, _lba: u32, _buf: &[u8; 512]) -> bool {
        false
    }
    fn try_read(&mut self, lba: u32, buf: &mut [u8; 512]) -> Option<bool> {
        if self.st.is_null() {
            return Some(false);
        }
        // SAFETY: `read` 와 같다
        let (cache, c) = unsafe { (&mut *HD.0.get(), (*self.st).client()) };
        match cache.read(c, u64::from(lba) * 512, &mut buf[..]) {
            Poll::Pending => None,
            Poll::Ready(Ok(512)) => {
                msx_core::ide::patch_old_image(lba, buf);
                Some(true)
            }
            Poll::Ready(_) => Some(false),
        }
    }
    fn writable(&self) -> bool {
        false
    }
}

/// USB 의 하드 이미지 파일에서 섹터를 막아 읽는 [`shell::hdprobe::Sectors`] (9.0.23 `hd_raw_read` 의 자리 — 이미지를 넣기 전에 DOS 종류를 볼 때 씀).
/// `scratch` 는 `Vol::read` 가 쓰는 임시 자리(`CH` 바이트 이상)
pub struct ImgSectors<'a> {
    st: &'a mut dyn Vol,
    tsc_hz: u64,
    path: &'a str,
    scratch: &'a mut [u8],
    secs: u32,
}

impl<'a> ImgSectors<'a> {
    pub fn new(
        st: &'a mut dyn Vol,
        tsc_hz: u64,
        path: &'a str,
        scratch: &'a mut [u8],
        secs: u32,
    ) -> Self {
        Self {
            st,
            tsc_hz,
            path,
            scratch,
            secs,
        }
    }
}

impl shell::hdprobe::Sectors for ImgSectors<'_> {
    fn read(&mut self, lba: u32, out: &mut [u8; 512]) -> bool {
        if lba >= self.secs {
            return false;
        }
        match self.st.read(
            self.tsc_hz,
            100,
            self.path,
            u64::from(lba) * 512,
            512,
            self.scratch,
        ) {
            Some(512) => {
                out.copy_from_slice(&self.scratch[..512]);
                true
            }
            _ => false,
        }
    }
}

/// USB 의 하드디스크 이미지를 IDE 에 이어 주는 쪽: IDE 가 맡겨 둔 섹터 일을 `HdCache` 로 처리한다. 기다리지 않는다
/// (캐시에 없으면 요청만 걸고 다음 프레임에 다시 본다 — 그동안 Z80 에는 BSY 가 보인다).
pub struct HardDisk {
    cache: &'static mut HdCache<CH, 4>,
    /// IDE 슬레이브 이미지의 캐시 (9.0.23 `hd2_secs`, 없으면 `None`) — 마스터가 있을 때만 붙는다
    cache2: Option<&'static mut HdCache<CH, 4>>,
    write_ok: bool,
    /// 읽기·쓰기가 실패해 IDE 에 오류를 돌려준 횟수
    pub errors: u32,
    /// 마지막으로 읽고 쓰기 일이 들어온 시각 (tsc, 0 = 아직 없음)
    pub act: u64,
    /// 읽어 둔 것이 어느 때의 USB 것인가 (`Storage::media_gen`)
    gen_seen: u32,
    /// 방금(약 0.17 초 안) 읽고 썼다 — 상태 단추·상태판의 "읽고 쓰는 중" 불. 프레임 고리가 `act` 로 정한다
    pub busy: bool,
}

impl HardDisk {
    /// 프레임마다: `act` 가 최근이면 `busy`
    pub fn tick_busy(&mut self, tsc_hz: u64) {
        self.busy = self.act != 0 && hal::time::tsc().wrapping_sub(self.act) < tsc_hz / 6;
    }

    /// 한 번만 부른다. `path` = 이미지의 USB 안 경로, `write_ok` = 쓰기 허용(옵트인 `DISKWRITE.TXT`)
    pub fn open(path: &'static str, write_ok: bool) -> Self {
        // SAFETY: 메인 코어에서 한 번만 빌린다.
        let cache = unsafe { &mut *HD.0.get() };
        let write_ok = write_ok && !read_only_path(path);
        cache.set_path(path);
        cache.set_external_poll(true); // 완료 큐는 `pump` 가 한 곳에서 비운다
        // SAFETY: 위와 같다 — 슬레이브 캐시도 메인 코어만 만지고, 마스터 `HardDisk` 가 살아 있는 동안 하나뿐이다(마스터를 뺄 때 슬레이브도 함께 사라진다).
        let cache2 = None;
        Self {
            cache,
            cache2,
            write_ok,
            errors: 0,
            act: 0,
            gen_seen: 0,
            busy: false,
        }
    }

    /// IDE 슬레이브에 이미지를 붙인다(9.0.23 `hd2_insert` 의 `P.hd_open(1, …)`): 이미 슬레이브가 있었으면 [`Self::close_slave`] 한 것으로 본다. `path` = 이미지의 USB 안 경로
    pub fn open_slave(&mut self, path: &'static str) {
        // SAFETY: 메인 코어에서 하나만 빌린다(`cache2` 가 `Some` 인 동안은 다시 부르지 않음 — 닫은 뒤에만).
        let cache = unsafe { &mut *HD2.0.get() };
        cache.set_unit(1); // 슬레이브 꼬리표 (정적 처음 값은 0 — 꼬리표를 만들기 전에)
        cache.set_path(path);
        cache.set_external_poll(true);
        self.cache2 = Some(cache);
    }

    /// 슬레이브를 뗀다(9.0.23 `hd_eject_unit(1)` 의 `P.hd_close(1)`). 밀린 쓰기는 부르는 쪽이 먼저 [`finish_all`] 로 끝낸다.
    pub fn close_slave(&mut self) {
        self.cache2 = None;
    }

    /// 슬레이브 이미지가 붙어 있다
    pub fn has_slave(&self) -> bool {
        self.cache2.is_some()
    }

    /// 프레임마다: IDE 가 맡긴 일을 처리한다(완료 큐는 [`pump`] 가 이미 비웠다). 장치 0 = 마스터 캐시, 장치 1 = 슬레이브 캐시.
    pub fn service(&mut self, st: &mut Storage, ide: &mut Ide) {
        let g = st.media_gen();
        if core::mem::replace(&mut self.gen_seen, g) != g {
            self.cache.forget();
            if let Some(c2) = self.cache2.as_deref_mut() {
                c2.forget();
            }
        }
        let c = st.client();
        while let Some((d, req)) = ide.pending() {
            self.act = hal::time::tsc().max(1);
            let cache: &mut HdCache<CH, 4> = match (d, self.cache2.as_deref_mut()) {
                (0, _) => &mut *self.cache,
                (_, Some(c2)) => c2,
                _ => {
                    // 슬레이브 이미지가 없는데 슬레이브에 일이 걸렸다 — 오류로 돌려준다
                    self.errors += 1;
                    ide.fail_request(d);
                    continue;
                }
            };
            match req {
                Req::Read(lba) => {
                    let mut b = [0u8; 512];
                    match cache.read(c, u64::from(lba) * 512, &mut b) {
                        Poll::Pending => break,
                        Poll::Ready(Ok(512)) => {
                            msx_core::ide::patch_old_image(lba, &mut b); // 9.0.23 hd_rd_cb
                            ide.complete_read(d, &b)
                        }
                        Poll::Ready(_) => {
                            self.errors += 1;
                            ide.fail_request(d);
                        }
                    }
                }
                Req::Write(lba) => {
                    if !self.write_ok {
                        self.errors += 1;
                        ide.fail_request(d); // 쓰기 허용 안 함 — 이미지는 그대로
                        continue;
                    }
                    match cache.write(c, u64::from(lba) * 512, ide.write_buf(d)) {
                        Poll::Pending => break,
                        Poll::Ready(Ok(())) => ide.complete_write(d),
                        Poll::Ready(Err(_)) => {
                            self.errors += 1;
                            ide.fail_request(d);
                        }
                    }
                }
            }
        }
    }

    /// 하드 이미지를 가상 하드 카트리지의 장치 2(`vhd_img`)로 이은 길: 하이퍼콜이 우편함에 건 섹터 일을 같은 캐시로 처리한다. 기다리지 않는다
    /// (캐시에 없으면 요청만 걸고 다음 프레임에 다시 본다 — 그동안 Z80 은 그 하이퍼콜에서 멈춰 있음).
    pub fn service_img(&mut self, st: &mut Storage, port: &mut msx_core::vhd::ImgPort) {
        let c = st.client();
        while let Some((wr, lba)) = port.request() {
            self.act = hal::time::tsc().max(1);
            if !wr {
                let mut b = [0u8; 512];
                match self.cache.read(c, u64::from(lba) * 512, &mut b) {
                    Poll::Pending => break,
                    Poll::Ready(Ok(512)) => {
                        msx_core::ide::patch_old_image(lba, &mut b); // 9.0.23 hd_rd_cb (vhd_sector 도 이 콜백을 씀)
                        port.complete_read(&b);
                    }
                    Poll::Ready(_) => {
                        self.errors += 1;
                        port.fail();
                    }
                }
            } else if !self.write_ok {
                self.errors += 1;
                port.fail(); // 쓰기 허용 안 함 — 이미지는 그대로
            } else {
                match self.cache.write(c, u64::from(lba) * 512, port.write_data()) {
                    Poll::Pending => break,
                    Poll::Ready(Ok(())) => port.complete_write(),
                    Poll::Ready(Err(_)) => {
                        self.errors += 1;
                        port.fail();
                    }
                }
            }
        }
    }

    /// 걸어 둔 읽기·쓰기가 없다.
    fn idle(&self) -> bool {
        self.cache.idle() && self.cache2.as_deref().is_none_or(HdCache::idle)
    }

    /// 쓰기가 한 번이라도 IO 코어에서 실패했나 (마스터·슬레이브)
    fn write_failed(&self) -> bool {
        self.cache.write_errors > 0 || self.cache2.as_deref().is_some_and(|c| c.write_errors > 0)
    }

    /// 완료 통지 하나를 그 꼬리표의 캐시에 넘긴다(읽은 자료는 마스터 캐시의 칸에 와 있다).
    fn handle(&mut self, d: &io_svc::Done) {
        if HdCache::<CH, 4>::unit_of(d.tag) == 1 {
            if let Some(c2) = self.cache2.as_deref_mut() {
                c2.handle_data(d, &self.cache.scratch_mut()[..]);
            }
        } else {
            self.cache.handle(d);
        }
    }
}

/// 진단 글 저장이 IO 코어에 걸려 있음 — [`finish_all`] 이 끝나길 기다리므로, 기다리는 요청(메뉴·상태 저장)과 완료가 섞이지 않는다
static DIAG_BUSY: AtomicBool = AtomicBool::new(false);
/// 마지막 진단 저장 결과 (`io_svc::status`, 아직 없으면 255)
static DIAG_LAST: AtomicU8 = AtomicU8::new(255);

/// 진단 글을 기다리지 않고 `LOG/DIAG.TXT` 로 보낸다(**옵트인** `LogDiag=1` 또는 사용자가 고름). 앞 것이 걸려 있거나 넣을 자리가 없으면 `false`. (시험판 전용)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 제품판: 부팅 기록이 없어 늘 `false`
#[inline(always)]
fn bootlog_busy() -> bool {
    false
}

/// 기다려서 쓴 부팅 기록 중 가장 오래 걸린 ms (시험판 전용)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 무선(ath10k) 켜기·스캔·접속 줄(IO 코어가 쌓은 것)을 부팅 기록으로 옮긴다 (시험판 전용)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// USB 를 넘겨받은 뒤 부팅 기록을 IO 코어 파일 서비스로 **기다려서** 쓴다 (첫 프레임 전의 단계 뒤·끝낼 때 — 시험판 전용).
/// 펌웨어 쓰기 길이 없는 동안 쌓인 줄(xHCI·무선·PCI 랜·소리 …)이 파일에 남게 한다. 다른 요청이 걸려 있지 않을 때만 부른다
/// (기다리는 동안 다른 꼬리표의 완료는 받을 곳이 없다). 넘겨받지 않았으면(`None`) 아무것도 안 한다 — 펌웨어 길은 `bootlog` 가 직접 쓴다.
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 제품판: 부팅 기록이 없다
#[inline(always)]
pub fn bootlog_save(_st: Option<&mut Storage>, _tsc_hz: u64) {}

/// 실행 중(메인 루프, 몇 초마다): 부팅 기록에 새 줄이 있으면 기다리지 않고 IO 코어로 보낸다. 결과는 [`pump`] 가 받는다 (시험판 전용).
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 마지막 진단 저장 결과: `None` = 아직 없음/걸려 있음, `Some(true)` = 됨 (시험판 전용)
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

/// 새 저장장치 구조(R4c)의 블록 클라이언트 — IDE(`BlockHdIo`)와 프레임 서비스(`BlockHd`)가 같은 것을 나눠 쓴다(메인 코어 하나, 겹쳐 부르지 않음).
pub type BlkCell = RefCell<BlkClient>;

/// IDE 에 끼우는 저장소: 거울·겹침판에 있으면 **같은 접근에서** 답하고(BSY 없음), 없으면 `None` 으로 요청을 올리게 한다.
pub struct BlockHdIo {
    pub cell: &'static BlkCell,
    pub write_ok: bool,
}

impl SectorIo for BlockHdIo {
    // 비동기 모드라 동기 경로는 쓰이지 않는다
    fn read(&mut self, _lba: u32, _buf: &mut [u8; 512]) -> bool {
        false
    }
    fn write(&mut self, _lba: u32, _buf: &[u8; 512]) -> bool {
        false
    }
    fn try_read(&mut self, lba: u32, buf: &mut [u8; 512]) -> Option<bool> {
        let mut c = self.cell.try_borrow_mut().ok()?;
        match c.read_sector(u64::from(lba), buf) {
            ReadResult::Ready => {
                msx_core::ide::patch_old_image(lba, buf); // 9.0.23 hd_rd_cb
                Some(true)
            }
            ReadResult::Pending => None,
            ReadResult::Range | ReadResult::Error(_) => Some(false),
        }
    }
    fn try_write(&mut self, lba: u32, buf: &[u8; 512]) -> Option<bool> {
        if !self.write_ok {
            return Some(false); // 쓰기 허용 안 함 — 이미지는 그대로
        }
        let mut c = self.cell.try_borrow_mut().ok()?;
        match c.write_sector(u64::from(lba), buf) {
            WriteResult::Ok => Some(true),
            WriteResult::Full => None,
            WriteResult::Range => Some(false),
        }
    }
}

/// 프레임마다 돌보는 쪽: 서버 응답 처리·IDE 가 올려 둔 요청 처리·끝낼 때 flush
pub struct BlockHd {
    cell: &'static BlkCell,
    write_ok: bool,
    /// IDE 에 오류를 돌려준 횟수
    pub errors: u32,
    /// 마지막으로 읽고 쓰기 일이 들어온 시각 (tsc, 0 = 아직 없음)
    pub act: u64,
    /// 방금 읽고 썼다 ([`HardDisk::busy`] 와 같음)
    pub busy: bool,
}

impl BlockHd {
    pub fn new(cell: &'static BlkCell, write_ok: bool) -> Self {
        Self {
            cell,
            write_ok,
            errors: 0,
            act: 0,
            busy: false,
        }
    }

    /// 프레임마다: `act` 가 최근이면 `busy`
    pub fn tick_busy(&mut self, tsc_hz: u64) {
        self.busy = self.act != 0 && hal::time::tsc().wrapping_sub(self.act) < tsc_hz / 6;
    }

    /// 프레임마다: 서버가 보낸 응답(ack)을 처리하고 겹침판을 쓰기 링으로 넘기며, IDE 가 맡긴(BSY) 요청을 이어서 처리한다.
    pub fn service(&mut self, ide: &mut Ide) {
        let Ok(mut c) = self.cell.try_borrow_mut() else {
            return;
        };
        c.service();
        while let Some((d, req)) = ide.pending() {
            self.act = hal::time::tsc().max(1);
            match req {
                Req::Read(lba) => {
                    let mut b = [0u8; 512];
                    match c.read_sector(u64::from(lba), &mut b) {
                        ReadResult::Ready => {
                            msx_core::ide::patch_old_image(lba, &mut b); // 9.0.23 hd_rd_cb
                            ide.complete_read(d, &b)
                        }
                        ReadResult::Pending => break,
                        ReadResult::Range | ReadResult::Error(_) => {
                            self.errors += 1;
                            ide.fail_request(d);
                        }
                    }
                }
                Req::Write(lba) => {
                    if !self.write_ok {
                        self.errors += 1;
                        ide.fail_request(d);
                        continue;
                    }
                    match c.write_sector(u64::from(lba), ide.write_buf(d)) {
                        WriteResult::Ok => ide.complete_write(d),
                        WriteResult::Full => break,
                        WriteResult::Range => {
                            self.errors += 1;
                            ide.fail_request(d);
                        }
                    }
                }
            }
        }
    }

    /// 밀린 쓰기를 다 보내고 장치 flush 까지 끝나길 기다린다(최대 5 초). 깨끗하면 `true`.
    pub fn flush(&mut self, tsc_hz: u64) -> bool {
        let end = hal::time::tsc() + 5 * tsc_hz;
        loop {
            let Ok(mut c) = self.cell.try_borrow_mut() else {
                return false;
            };
            c.service();
            match c.flush_state() {
                FlushState::Clean => return true,
                FlushState::Failed(_) => return false,
                FlushState::Busy(_) => {}
            }
            drop(c);
            if hal::time::tsc() > end {
                return false;
            }
            core::hint::spin_loop();
        }
    }

    /// 쓰기가 막혀 오류가 났는가(끈끈한 오류)
    pub fn failed(&self) -> bool {
        self.cell
            .try_borrow()
            .is_ok_and(|c| c.sticky_error().is_some())
    }
}

pub fn pump(st: &mut Storage, mut hd: Option<&mut HardDisk>, mut ds: Option<&mut DiskSync>) {
    if let Some(x) = ds.as_deref_mut() {
        x.apply_stolen();
    }
    let c = st.client();
    loop {
        let buf: &mut [u8] = match hd.as_deref_mut() {
            Some(h) => h.cache.scratch_mut(),
            // SAFETY: 메인 코어 한 줄기. `ImgReader` 는 기계가 프레임을 도는 중에만 이 칸을 쓰고 그때 `pump` 는 안 불린다
            None => unsafe { &mut *IMG_SCR.0.get() },
        };
        let Some(d) = c.poll(buf) else { break };
        note_bad(&d);
        if sync_offer(&d, buf) {
            continue; // 기다리는 쪽의 것
        }
        match classify(d.tag) {
            Owner::Rom => crate::romio::deliver(&d, buf),
            Owner::Pick => pickio::deliver(&d, buf),
            Owner::Bootlog => {
            }
            Owner::Diag => {
                DIAG_LAST.store(d.status, Ordering::Relaxed);
                DIAG_BUSY.store(false, Ordering::Relaxed);
            }
            Owner::BgSave => bg_done(d.status),
            Owner::SetSave => set_done(d.status),
            Owner::SramSave => shell::doneroute::sram_done(d.status),
            Owner::Dirs => dirs_done(),
            Owner::Copy => copy_done(d.status, d.value),
            // 받을 곳을 안 넘겨받았으면(파일 창·설정 저장 같은 자리) 버리지 않고 정적 칸으로 — `StaticSinks` 가 세어 두거나 캐시에 넣는다
            Owner::Floppy(n) => match ds.as_deref_mut() {
                Some(x) => x.on_done(&d),
                None => StaticSinks.floppy(n, &d),
            },
            Owner::Hard(u) => {
                if let Some(h) = hd.as_deref_mut() {
                    h.handle(&d);
                } else {
                    // SAFETY: 받는 칸이 없을 때 위에서 자료를 담은 칸(`IMG_SCR`, 메인 코어 한 줄기)을 읽기만 한다
                    StaticSinks.hard(u, &d, unsafe { &*IMG_SCR.0.get() });
                }
            }
            // 직접 접근: 기다리지 않는 읽기(가상 하드)의 것이면 받아 두고, 아니면(시간 초과로 포기한 늦은 완료) 버림
            Owner::Direct => crate::usbdirect::ahead_deliver(&d, buf),
            // 기다리는 요청의 늦은 완료(기다리던 쪽이 시간 초과로 포기한 것)와 모르는 꼬리표는 버린다
            Owner::Sync | Owner::Unknown => {}
        }
    }
}

/// 기본 폴더 만들기의 한 걸음 (`shell::defdirs`, 메인 고리에서 프레임마다). 넘겨받은 USB 는 IO 코어에 요청만 걸고, 펌웨어 길은 한 조각만 만든다
pub fn default_dirs_step(job: &mut DefDirs, v: &mut dyn Vol, tsc_hz: u64) {
    if let Some(st) = v.storage() {
        if !st.stick_present() {
            job.abandon();
        } else if !bg_busy() {
            job.step_posted(|d| {
                io_boot::allow_writes();
                st.client().mkdir(DIRS_TAG, d)
            });
        }
        return;
    }
    let back = v.vol_cur();
    v.vol_select(0);
    job.step_sliced(tsc_hz, hal::time::tsc, |d| {
        let _ = v.mkdir(tsc_hz, d, &mut []);
    });
    v.vol_select(back);
}

/// 폴더가 필요한 일(창·저장·끝내기) 앞: 남은 기본 폴더를 지금 마저 만든다. 넘겨받은 USB 는 완료를 `pump` 로 갈라 받으며 최대 10 초
pub fn default_dirs_finish(
    job: &mut DefDirs,
    v: &mut dyn Vol,
    mut hd: Option<&mut HardDisk>,
    mut ds: Option<&mut DiskSync>,
    tsc_hz: u64,
) {
    if v.storage().is_some() {
        let end = hal::time::tsc() + 10 * tsc_hz;
        while !job.done() && hal::time::tsc() < end {
            default_dirs_step(job, v, tsc_hz);
            if let Some(st) = v.storage() {
                pump(st, hd.as_deref_mut(), ds.as_deref_mut());
            }
            core::hint::spin_loop();
        }
        return;
    }
    let back = v.vol_cur();
    v.vol_select(0);
    job.finish_sliced(|d| {
        let _ = v.mkdir(tsc_hz, d, &mut []);
    });
    v.vol_select(back);
}

/// 끝내기 정리 대기의 한 걸음: 완료를 받고(`pump`) 플로피 저장을 이어 몰고(`tick`), 플로피·가상 하드 되쓰기가 아직 남았는지 돌려준다.
/// `finish_all` 이 5 초 안에 못 끝낸 되쓰기를 15 초 정리 대기가 마저 기다리게 하려는 것 (끝낼 때 깨지는 것이 멈춤보다 나쁨).
pub fn exit_disks_step(
    st: &mut Storage,
    drvs: &mut [FdcDrive<'_>],
    mut hd: Option<&mut HardDisk>,
    mut ds: Option<&mut DiskSync>,
    tsc_hz: u64,
) -> bool {
    pump(st, hd.as_deref_mut(), ds.as_deref_mut());
    if let Some(d) = ds.as_deref_mut() {
        d.tick(st, drvs, hal::time::tsc(), tsc_hz);
    }
    let floppy = ds.as_deref().is_some_and(|d| d.busy(drvs));
    let hard = hd.as_deref().is_some_and(|h| !h.idle());
    floppy || hard
}

/// 끝낼 때(또는 메뉴로 들어가기 전): 플로피 바뀐 곳·하드디스크 쓰기 모두 IO 코어에서 끝나길 기다린다(최대 5 초).
/// 반환: (플로피 저장 성공, 하드디스크 쓰기 성공) — 없는 쪽은 `true`.
pub fn finish_all(
    st: &mut Storage,
    drvs: &mut [FdcDrive<'_>],
    mut hd: Option<&mut HardDisk>,
    mut ds: Option<&mut DiskSync>,
    tsc_hz: u64,
) -> (bool, bool) {
    if let Some(d) = ds.as_deref_mut() {
        d.restart();
    }
    let wait_from = hal::time::tsc();
    let end = hal::time::tsc() + 5 * tsc_hz;
    loop {
        pump(st, hd.as_deref_mut(), ds.as_deref_mut());
        let now = hal::time::tsc();
        let floppy_done = ds
            .as_deref_mut()
            .is_none_or(|d| d.tick(st, drvs, now, tsc_hz) && !d.busy(drvs));
        let hd_done = hd.as_deref().is_none_or(HardDisk::idle);
        if floppy_done
            && hd_done
            && !DIAG_BUSY.load(Ordering::Relaxed)
            && !bootlog_busy()
            && !set_busy()
            && !shell::doneroute::sram_busy()
        {
            break;
        }
        // USB 메모리가 빠져 있으면(끊김 포함) 남은 일은 끝날 수 없다 — 5 초를 다 기다리지 않는다 (2026-12-21 실기: 끊긴 뒤 끝낼 때 10 초 멈춤)
        if now > end || !st.stick_present() {
            break;
        }
        core::hint::spin_loop();
    }
    crate::bootlog::diag_waited(wait_from, "finish_all"); // diag 전용 (제품판은 빈 함수)
    let f = ds.as_deref().is_none_or(|d| d.errors == 0 && !d.busy(drvs));
    let h = hd
        .as_deref()
        .is_none_or(|h| h.idle() && !h.write_failed() && h.errors == 0);
    (f, h)
}

// made in Kim.T.W. 수정일 : 2026-12-30
//! X86 Multimedia 의 USB 직접 접근(`msx_core::mmusb`)과 USB MP3 직접 재생(`mvsnd` 0Ch)이 쓰는 실제 USB: 넘겨받은 부팅 USB 의 **IO 코어 파일 서비스**(`io_svc`)로
//! 폴더 목록과 파일 읽기를 한다. 부팅 USB **한 개**를 한 드라이브("USB (boot)", 키 `0:`)로 보이고, 루트 = USB 루트, 경로 구분은 `/`.
//!
//! 메인 코어가 MSX 포트를 처리하는 중에 **시간 제한을 둔 동기 요청**을 한다(요청 → 완료를 기다림, 한 건 최대 2 초). 목록은 한 번에 한 폴더(서비스가 조각으로 주면 이어서),
//! 읽기는 호출마다 최대 64 KiB. 서비스 경로는 64 바이트까지라 깊은 폴더·긴 이름(한글은 글자당 3 바이트)은 못 열 수 있다(그 항목은 열리지 않음).
//!
//! 기다리는 동안 다른 요청의 완료가 먼저 나오면 버리지 않고 임자에게 넘긴다(`shell::doneroute`): 플로피 저장 동기화는 [`STOLEN_DONE`] 등에 세어 두고
//! `usbmenu::pump` 가 대신 반영하고, 하드디스크 캐시의 읽기·쓰기 완료(읽은 자료 포함)는 그 캐시 칸에 바로 넣는다 — 그래서 하드 이미지를 쓰는 동안에도 이 연결을 달 수 있다.
//! 이 연결의 요청 꼬리표는 [`shell::doneroute::DIRECT_BASE`] 갈래라 다른 사용자의 꼬리표와 안 겹친다(시간 초과로 버려진 요청의 늦은 완료는 `pump` 가 버림).
#![allow(unsafe_code)] // 넘겨받은 USB 저장소(`Storage`)를 기계와 메인 고리가 함께 쓰려고 날 포인터로 쥠 — P5 에서 io-boot 쪽 공유 핸들로

use crate::usbmenu::StaticSinks;
use core::sync::atomic::{AtomicU32, AtomicU64};
use io_boot::{CH, Storage};
use io_svc::dirent::{self, Kind};
use msx_core::mmusb::{NAME_LEN, UsbEnt, UsbHost, UsbVol};
use shell::doneroute::{direct_tag, route, wait_done};

/// 가로챈 플로피 저장 동기화 완료 수 (드라이브 칸별), 오류 수, 저장한 바이트 — `usbmenu::DiskSync::apply_stolen` 이 가져가 0 으로 되돌림
pub static STOLEN_DONE: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
pub static STOLEN_ERR: [AtomicU32; 2] = [AtomicU32::new(0), AtomicU32::new(0)];
pub static STOLEN_BYTES: AtomicU64 = AtomicU64::new(0);

/// 요청 하나를 기다리는 최대 시간 (초)
const WAIT_SECS: u64 = 2;

use shell::usbahead::{AHEAD, Look, PRE, RING, Seq, Slot, VRING};

/// 메인 코어 한 줄기에서만 만지는 칸 (기계가 프레임을 도는 중의 `UsbDirect`, 그 사이의 `pump`)
struct MainOnly<T>(core::cell::UnsafeCell<T>);
// SAFETY: 메인 코어 한 줄기에서만 순서대로 쓴다 (위 설명)
unsafe impl<T> Sync for MainOnly<T> {}

/// 받아 두는 칸: 처음 [`RING`] 개([`VHD`]..) = 가상 하드 섹터 읽기(지금 덩어리 + 미리 걸어 둔 다음 덩어리들), [`STREAM`] = 소리 흐름(MP3·WAV·FLAC 직접 재생).
/// 따로 두어 서로 받은 덩어리를 밀어내지 않는다
const VHD: usize = 0;
const STREAM: usize = RING;
/// 영상 재생(X86MV)의 화면 읽기·소리 조각 읽기 칸 — 둘이 서로(그리고 소리 흐름·가상 하드와) 받은 덩어리를 밀어내지 않게 따로 둔다
const VID_DRAW: usize = RING + 1;
const VID_FEED: usize = RING + 2;
/// 영상 재생의 화면 읽기가 받아 두는 창 ([`VRING`] 칸). [`VID_DRAW`] 는 시간 재기에만 씀
const VID_RING: usize = RING + 3;
/// 칸 수
const SLOTS: usize = VID_RING + VRING;

static AHEAD_BOX: MainOnly<[Slot; SLOTS]> = MainOnly(core::cell::UnsafeCell::new([const { Slot::new() }; SLOTS]));
/// 가상 하드 읽기가 같은 파일을 이어서 읽는지의 기억
static SEQ_BOX: MainOnly<Seq> = MainOnly(core::cell::UnsafeCell::new(Seq::new()));

fn seq() -> &'static mut Seq {
    // SAFETY: [`ahead`] 와 같은 약속 (메인 코어 한 줄기)
    unsafe { &mut *SEQ_BOX.0.get() }
}

/// 기다리지 않는 쓰기([`UsbHost::write_file_nb`], 가상 하드 되쓰기) 하나: 맡긴 요청과 그 답
struct WrPend {
    /// 맡긴 요청의 꼬리표 (0 = 없음)와 건 시각(TSC)
    tag: u32,
    t0: u64,
    /// 맡긴 쓰기의 경로·길이·내용 지문 (같은 쓰기를 다시 물었는지 가림)
    path: [u8; io_svc::PATH_MAX],
    plen: usize,
    len: usize,
    hash: u64,
    /// 받은 답 (다시 물을 때 넘겨주고 지움)
    done: Option<io_svc::Done>,
}

static WR_BOX: MainOnly<WrPend> = MainOnly(core::cell::UnsafeCell::new(WrPend {
    tag: 0,
    t0: 0,
    path: [0; io_svc::PATH_MAX],
    plen: 0,
    len: 0,
    hash: 0,
    done: None,
}));

fn wr() -> &'static mut WrPend {
    // SAFETY: [`ahead`] 와 같은 약속
    unsafe { &mut *WR_BOX.0.get() }
}

/// 내용 지문 (FNV-1a 64)
fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

/// 폴더 목록 쪽 기억 (`list_range`): X86MP3·X86MV 가 목록의 파일마다 긴 이름·경로를 물으면(`mmfind::resolve`) 그때마다 폴더를 32 개씩 처음부터 다시 읽어
/// 메인 코어가 USB 를 기다렸다(2026-12-20 실기 `usb routes: find path n=115 max=244 ms`). 같은 쪽은 [`LS_KEEP_SECS`] 동안 기억해 두었다가 바로 준다.
const LS_PAGES: usize = 12;
const LS_PAGE: usize = 32;
/// 기억이 믿을 수 있는 시간 (초) — 이 앞서 바깥(저장·캡처 등)에서 폴더에 파일이 생겨도 이 시간 뒤엔 다시 읽는다
const LS_KEEP_SECS: u64 = 60;

struct LsPage {
    used: bool,
    plen: usize,
    path: [u8; io_svc::PATH_MAX],
    skip: u32,
    /// 부른 쪽이 받으려던 항목 수 (같은 값일 때만 맞음)
    want: usize,
    stored: usize,
    consumed: u32,
    at: u64,
    ents: [UsbEnt; LS_PAGE],
}

impl LsPage {
    const fn new() -> Self {
        Self {
            used: false,
            plen: 0,
            path: [0; io_svc::PATH_MAX],
            skip: 0,
            want: 0,
            stored: 0,
            consumed: 0,
            at: 0,
            ents: [UsbEnt::zero(); LS_PAGE],
        }
    }
}

struct LsMem {
    pages: [LsPage; LS_PAGES],
    /// 다음에 덮어쓸 칸 (돌아가며)
    next: usize,
}

static LS_BOX: MainOnly<LsMem> = MainOnly(core::cell::UnsafeCell::new(LsMem {
    pages: [const { LsPage::new() }; LS_PAGES],
    next: 0,
}));

fn ls() -> &'static mut LsMem {
    // SAFETY: [`ahead`] 와 같은 약속 (메인 코어 한 줄기)
    unsafe { &mut *LS_BOX.0.get() }
}

/// 쓰기·지우기를 맡기거나 막대가 바뀌면 폴더 목록 기억을 모두 버린다
fn ls_forget() {
    for p in ls().pages.iter_mut() {
        p.used = false;
    }
}

/// 쓰기·지우기를 맡기면 앞당겨 읽어 둔 덩어리는 낡았을 수 있다 — 버리고, 걸어 둔 읽기의 답도 버린다(차례로 처리되니 다음 읽기는 새 내용)
fn ahead_forget() {
    ls_forget();
    for a in aheads().iter_mut() {
        a.forget();
    }
}

/// 이 막대 세대에서 받아 둔 칸인가: 바뀌었으면(막대를 바꿔 꽂음) 모든 칸을 비운다
fn ahead_check_media(gen_now: u32) {
    static GEN: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    if GEN.swap(gen_now, core::sync::atomic::Ordering::Relaxed) != gen_now {
        ahead_forget();
    }
}

fn aheads() -> &'static mut [Slot; SLOTS] {
    // SAFETY: `MainOnly` 의 약속 — 메인 코어 한 줄기에서, 이 함수가 준 참조를 쥔 채로 다시 부르지 않는다
    unsafe { &mut *AHEAD_BOX.0.get() }
}

fn ahead(slot: usize) -> &'static mut Slot {
    &mut aheads()[slot]
}

/// 직접 접근 꼬리표의 완료 하나 — 기다리지 않는 읽기의 것이면 받아 둔다 (아니면 버림: 시간 초과로 포기한 요청의 늦은 완료)
pub fn ahead_deliver(d: &io_svc::Done, data: &[u8]) {
    let w = wr();
    if w.tag != 0 && d.tag == w.tag {
        w.tag = 0;
        w.done = Some(*d);
        return;
    }
    let Some((i, a)) = aheads().iter_mut().enumerate().find(|(_, a)| a.tag != 0 && a.tag == d.tag) else {
        return;
    };
    let _ = i;
    // BUSY = IO 코어의 읽기 결과 칸(`RD_BUFS` 3개)이 모자라 못 받음 — 실패가 아니라 다시 걸기 (칸 4개라 동시에 4개가 걸리면 생김)
    a.deliver(d.status == io_svc::status::OK, d.status == io_svc::status::BUSY, d.value as usize, data);
}

pub struct UsbDirect {
    /// 넘겨받은 저장소. 메인 코어 한 줄기에서, 이 연결이 불리는 동안(기계가 한 프레임 도는 중)에만 쓰고 그 사이 메인의 다른 코드는 같은 저장소를 쓰지 않는다
    st: *mut Storage,
    scratch: &'static mut [u8],
    tsc_hz: u64,
    tag: u32,
    /// 진단: 보낸 요청 수 / 시간 초과 수 / 가장 오래 걸린 요청(ms)
    pub reqs: u32,
    pub timeouts: u32,
    pub slow_ms: u32,
    /// 마지막 쓰기 실패 이유 (`msx_core::mmusb::WERR_*`, 성공하면 0)
    werr: u8,
    /// 진단: 쓰기 성공·실패 수
    pub wr_ok: u32,
    pub wr_fail: u32,
    /// 영상 창을 쓰는 두 줄(0 화면, 1 MP4 소리)의 지금 줄과 저마다의 지금 덩어리 시작
    vid_lane: usize,
    vid_at: [Option<u32>; 2],
}

impl UsbDirect {
    /// `scratch` 는 [`CH`] 바이트 이상이어야 한다.
    pub fn new(st: *mut Storage, scratch: &'static mut [u8], tsc_hz: u64) -> Self {
        Self {
            st,
            scratch,
            tsc_hz,
            tag: 0,
            reqs: 0,
            timeouts: 0,
            slow_ms: 0,
            werr: 0,
            wr_ok: 0,
            wr_fail: 0,
            vid_lane: 0,
            vid_at: [None; 2],
        }
    }

    fn storage(&mut self) -> &mut Storage {
        // SAFETY: `st` 는 `main` 이 가진 `Option<Storage>` 안을 가리키고(프로그램이 끝날 때까지 안 움직임), 이 함수는 기계가 포트·소리를 처리하는 동안에만 불린다.
        // 그때 메인의 다른 코드(키 읽기·pump)는 돌지 않아 같은 저장소에 동시에 닿는 일이 없다 — 한 줄기 안에서 순서대로만 쓴다.
        unsafe { &mut *self.st }
    }

    fn next_tag(&mut self) -> u32 {
        self.tag = self.tag.wrapping_add(1);
        direct_tag(self.tag)
    }

    fn ms(&self) -> u32 {
        (hal::time::tsc() / (self.tsc_hz / 1000).max(1)) as u32
    }

    /// 경로 `0:/폴더/파일` → 서비스 경로 `폴더/파일` (64 바이트 이하, UTF-8). 못 만들면 `None`
    fn svc_path<'b>(p: &[u8], out: &'b mut [u8; io_svc::PATH_MAX]) -> Option<&'b str> {
        let p = p.strip_prefix(b"0:").unwrap_or(p);
        let mut n = 0usize;
        let mut started = false;
        for &c in p {
            let c = if c == b'\\' { b'/' } else { c };
            if !started && c == b'/' {
                continue;
            }
            started = true;
            *out.get_mut(n)? = c;
            n += 1;
        }
        core::str::from_utf8(&out[..n]).ok()
    }

    /// 요청 `tag` 의 완료를 최대 `secs` 초 기다린다 (데이터는 `scratch` 앞에 담김). 시간 초과면 `None`.
    /// 기다리는 동안 꺼낸 남의 완료(하드 이미지 캐시·플로피 저장 동기화·진단 글)는 버리지 않고 임자에게 넘긴다(`doneroute::wait_done`, 받는 쪽 `usbmenu::StaticSinks`)
    fn wait(&mut self, tag: u32, t0: u64, secs: u64) -> Option<io_svc::Done> {
        let end = t0 + self.tsc_hz * secs;
        let st = self.st;
        // SAFETY: `storage()` 와 같은 이유. (`scratch` 와 겹치지 않게 필드를 따로 빌림)
        let c = unsafe { &mut *st }.client();
        // USB 메모리가 빠졌다고 IO 코어가 알리면 남은 시간을 기다리지 않는다 (뽑힌 뒤 최대 `secs` 초 멈춤을 줄임)
        let d = wait_done(c, self.scratch, tag, &mut StaticSinks, || {
            hal::time::tsc() > end || io_boot::stick_out()
        });
        if d.is_none() {
            self.timeouts += 1;
        }
        d
    }

    /// 요청을 넣고(대기열이 차 있으면 기다림) 완료를 받는다
    fn call(
        &mut self,
        post: impl Fn(&mut io_boot::Svc, u32) -> Result<(), io_svc::PostError>,
    ) -> Option<io_svc::Done> {
        self.call_secs(WAIT_SECS, post)
    }

    /// [`UsbDirect::call`] 인데 완료를 `secs` 초까지 기다린다 (큰 파일 쓰기)
    fn call_secs(
        &mut self,
        secs: u64,
        post: impl Fn(&mut io_boot::Svc, u32) -> Result<(), io_svc::PostError>,
    ) -> Option<io_svc::Done> {
        // USB 메모리가 빠져 있으면 기다리지 않고 바로 실패 (예전엔 매번 펌웨어 길로 쓰다 실패하며 본 코어가 200 ms 넘게 멈췄음)
        if !self.storage().stick_present() {
            return None;
        }
        let t0 = hal::time::tsc();
        let tag = self.next_tag();
        self.reqs += 1;
        loop {
            match post(self.storage().client(), tag) {
                Ok(()) => break,
                Err(io_svc::PostError::Busy) if hal::time::tsc() < t0 + self.tsc_hz * WAIT_SECS => {
                    core::hint::spin_loop()
                }
                Err(_) => return None,
            }
        }
        let d = self.wait(tag, t0, secs);
        let took = ((hal::time::tsc() - t0) / (self.tsc_hz / 1000).max(1)) as u32;
        self.slow_ms = self.slow_ms.max(took);
        d
    }
}

impl UsbHost for UsbDirect {
    fn vols(&mut self, out: &mut [UsbVol]) -> i32 {
        let Some(v) = out.first_mut() else { return 0 };
        v.set("USB (boot)", "0:", true);
        1
    }

    fn list(&mut self, dir: &[u8], out: &mut [UsbEnt]) -> i32 {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(path) = Self::svc_path(dir, &mut pb) else {
            return -1;
        };
        let mut skip = 0u32;
        let mut n = 0usize;
        loop {
            let Some(d) = self.call(|c, tag| c.list(tag, path, skip)) else {
                return if n > 0 { n as i32 } else { -1 };
            };
            if d.status != io_svc::status::OK {
                return if n > 0 { n as i32 } else { -1 };
            }
            let (count, more, used) = d.list_info();
            for e in dirent::entries(&self.scratch[..used.min(CH)]) {
                if n >= out.len() {
                    break;
                }
                if e.name.len() >= NAME_LEN {
                    continue; // 이름이 우리 상자보다 김 — 뺌
                }
                if out[n].set(
                    e.name,
                    e.kind == Kind::Dir,
                    e.size.min(u64::from(u32::MAX)) as u32,
                ) {
                    n += 1;
                }
            }
            skip += count;
            if !more || count == 0 || n >= out.len() {
                break;
            }
        }
        n as i32
    }

    fn list_range(&mut self, dir: &[u8], skip: u32, out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        msx_core::mmusb::usb_route(msx_core::mmusb::ROUTE_FIND); // 시험판 길 이름표
        let r = self.list_range_inner(dir, skip, out);
        msx_core::mmusb::usb_route(0);
        r
    }

    /// 영상 재생의 기다리지 않는 읽기: `which` 0 = 화면 칸, 그 밖 = 소리 조각 칸
    fn read_vid_nb(&mut self, which: u8, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        // 0 = 화면, 2 = MP4 소리 (둘 다 영상 창, 줄만 다름), 1 = MV 소리 조각
        self.vid_lane = usize::from(which == 2);
        self.nb_read(if which == 1 { VID_FEED } else { VID_DRAW }, path, off, buf)
    }

    /// 기다리지 않는 읽기 (가상 하드 칸)
    fn read_at_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        self.nb_read(VHD, path, off, buf)
    }

    /// 기다리지 않는 읽기 (소리 흐름 칸)
    fn read_stream_nb(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        self.nb_read(STREAM, path, off, buf)
    }

    fn nb_chunk(&self) -> u32 {
        AHEAD as u32
    }

    fn read_at(&mut self, path: &[u8], off: u32, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return false;
        };
        // 서비스가 한 번에 주는 것은 CH(64 KiB)까지: 더 큰 읽기는 나눠서 (2026-12-23: 영상을 건너뛴 자리의 첫 그림이 이보다 크면 못 읽어 그림이 깨지거나 멈췄음)
        for (k, part) in buf.chunks_mut(CH).enumerate() {
            let len = part.len();
            let Some(at) = u64::from(off).checked_add((k * CH) as u64) else {
                return false;
            };
            let Some(d) = self.call(|c, tag| c.read(tag, p, at, len)) else {
                return false;
            };
            if d.status != io_svc::status::OK || d.value as usize != len {
                return false;
            }
            part.copy_from_slice(&self.scratch[..len]);
        }
        true
    }

    fn sep(&self) -> u8 {
        b'/'
    }

    fn now_ms(&mut self) -> Option<u32> {
        Some(self.ms())
    }

    /// 넘겨받은 USB 는 서비스로 쓴다 (쓰기 허락은 부팅 때 `io_boot::allow_writes`). 쓰기 보호 USB 는 쓸 때 장치 오류로 알린다
    fn can_write(&self) -> bool {
        true
    }

    /// 기다리지 않는 쓰기: 파일 하나를 IO 코어에 맡기고 `None`. 같은 경로·같은 내용으로 다시 부르면 답이 왔을 때 `Some(성공)`.
    /// 64 KiB 를 넘는 파일은 예전처럼 기다린다(모음 버퍼에 여러 번 넣어야 함 — MSX 파일에는 드묾)
    fn write_file_nb(&mut self, path: &[u8], data: &[u8]) -> Option<bool> {
        if data.len() > CH {
            return Some(self.write_file(path, data));
        }
        if !self.storage().stick_present() {
            return Some(self.wfail(msx_core::mmusb::WERR_IO));
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return Some(self.wfail(msx_core::mmusb::WERR_PATH));
        };
        let pbytes = p.as_bytes();
        let h = fnv(data);
        // 맡긴 쓰기가 있으면 큐를 한 번 훑어 답을 받는다 (남의 완료는 임자에게)
        if wr().tag != 0 {
            let st = self.st;
            // SAFETY: `storage()` 와 같은 이유
            let c = unsafe { &mut *st }.client();
            while let Some(d) = c.poll(self.scratch) {
                route(&d, self.scratch, &mut StaticSinks);
                if wr().tag == 0 {
                    break;
                }
            }
        }
        let w = wr();
        let same = w.path[..w.plen] == *pbytes && w.len == data.len() && w.hash == h;
        if w.tag != 0 {
            if hal::time::tsc() > w.t0 + self.tsc_hz * 30 {
                w.tag = 0; // 너무 오래 — 실패로 (늦은 답은 버려짐)
                return Some(self.wdone(None));
            }
            return None; // 아직 (다른 쓰기를 맡겼으면 그것이 끝날 때까지 기다리게)
        }
        if let Some(d) = w.done.take()
            && same
        {
            w.plen = 0;
            return Some(self.wdone(Some(d)));
        }
        io_boot::allow_writes();
        ahead_forget();
        let tag = self.next_tag();
        match self.storage().client().save(tag, p, data) {
            Ok(()) => {
                self.reqs += 1;
                let w = wr();
                w.tag = tag;
                w.t0 = hal::time::tsc();
                w.path[..pbytes.len()].copy_from_slice(pbytes);
                w.plen = pbytes.len();
                w.len = data.len();
                w.hash = h;
                w.done = None;
                None
            }
            Err(io_svc::PostError::Busy) => None, // 대기열이 참 — 다음에
            Err(_) => Some(self.wfail(msx_core::mmusb::WERR_IO)),
        }
    }

    /// 기다리지 않는 폴더 만들기: 맡기기만 하고 결과는 안 봄 (대기열이 차 있으면 기다리는 길로)
    fn make_dir_nb(&mut self, path: &[u8]) -> bool {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        if !self.storage().stick_present() {
            return self.wfail(msx_core::mmusb::WERR_IO);
        }
        io_boot::allow_writes();
        let tag = self.next_tag();
        match self.storage().client().mkdir(tag, p) {
            Ok(()) => true,
            Err(_) => self.make_dir(path),
        }
    }

    /// 기다리지 않는 파일 지우기: 맡기기만 하고 결과는 안 봄
    fn delete_file_nb(&mut self, path: &[u8]) -> bool {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        if !self.storage().stick_present() {
            return self.wfail(msx_core::mmusb::WERR_IO);
        }
        io_boot::allow_writes();
        ahead_forget();
        let tag = self.next_tag();
        match self.storage().client().remove(tag, p) {
            Ok(()) => true,
            Err(_) => self.delete_file(path),
        }
    }

    fn write_file(&mut self, path: &[u8], data: &[u8]) -> bool {
        use io_svc::status::{NO_SPACE, OK};
        ahead_forget();
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        io_boot::allow_writes();
        if data.len() <= CH {
            let d = self.call_secs(30, |c, tag| c.save(tag, p, data));
            return self.wdone(d);
        }
        // 큰 파일: 모음 버퍼에 64 KiB 씩 넣고 한 번에 저장
        for (k, part) in data.chunks(CH).enumerate() {
            match self.call_secs(30, |c, tag| c.append(tag, (k * CH) as u64, part)) {
                Some(d) if d.status == OK => {}
                Some(d) if d.status == NO_SPACE => return self.wfail(msx_core::mmusb::WERR_FULL), // 모음 버퍼보다 큼
                d => return self.wdone(d),
            }
        }
        let total = data.len() as u64;
        let d = self.call_secs(120, |c, tag| c.commit(tag, p, total));
        self.wdone(d)
    }

    fn make_dir(&mut self, path: &[u8]) -> bool {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        io_boot::allow_writes();
        let d = self.call_secs(30, |c, tag| c.mkdir(tag, p));
        self.wdone(d)
    }

    fn delete_file(&mut self, path: &[u8]) -> bool {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return self.wfail(msx_core::mmusb::WERR_PATH);
        };
        io_boot::allow_writes();
        ahead_forget();
        let d = self.call_secs(30, |c, tag| c.remove(tag, p));
        self.wdone(d)
    }

    fn write_error(&self) -> u8 {
        self.werr
    }
}

impl UsbDirect {
    fn list_range_inner(&mut self, dir: &[u8], skip: u32, out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        let mut pb = [0u8; io_svc::PATH_MAX];
        let path = Self::svc_path(dir, &mut pb)?;
        // 같은 쪽을 최근에 읽었으면 USB 를 부르지 않고 기억에서 바로 (막대가 바뀌었거나 빠졌으면 먼저 버림)
        let cacheable = out.len() <= LS_PAGE;
        if cacheable {
            ahead_check_media(self.storage().media_gen());
            let now = hal::time::tsc();
            let keep = self.tsc_hz.saturating_mul(LS_KEEP_SECS);
            if let Some(p) = ls().pages.iter().find(|p| {
                p.used
                    && p.skip == skip
                    && p.want == out.len()
                    && p.path[..p.plen] == *path.as_bytes()
                    && now.wrapping_sub(p.at) < keep
            }) {
                out[..p.stored].copy_from_slice(&p.ents[..p.stored]);
                return Some((p.stored, p.consumed));
            }
        }
        let r = self.list_range_call(path, skip, out);
        if cacheable
            && let Some((stored, consumed)) = r
            && path.len() <= io_svc::PATH_MAX
        {
            let m = ls();
            let i = m.next;
            m.next = (i + 1) % LS_PAGES;
            let p = &mut m.pages[i];
            p.used = true;
            p.plen = path.len();
            p.path[..path.len()].copy_from_slice(path.as_bytes());
            p.skip = skip;
            p.want = out.len();
            p.stored = stored;
            p.consumed = consumed;
            p.at = hal::time::tsc();
            p.ents[..stored].copy_from_slice(&out[..stored]);
        }
        r
    }

    /// 실제로 IO 코어에 폴더 목록을 청해 한 쪽을 받는다
    fn list_range_call(&mut self, path: &str, skip: u32, out: &mut [UsbEnt]) -> Option<(usize, u32)> {
        let (mut stored, mut consumed) = (0usize, 0u32);
        loop {
            let d = self.call(|c, tag| c.list(tag, path, skip + consumed));
            let Some(d) = d.filter(|d| d.status == io_svc::status::OK) else {
                return if consumed > 0 {
                    Some((stored, consumed))
                } else {
                    None
                };
            };
            let (count, more, used) = d.list_info();
            let mut seen = 0u32;
            for e in dirent::entries(&self.scratch[..used.min(CH)]) {
                if stored >= out.len() {
                    break;
                }
                seen += 1;
                if e.name.len() >= NAME_LEN {
                    continue; // 이름이 우리 상자보다 김 — 뺌
                }
                if out[stored].set(
                    e.name,
                    e.kind == Kind::Dir,
                    e.size.min(u64::from(u32::MAX)) as u32,
                ) {
                    stored += 1;
                }
            }
            consumed += seen;
            if stored >= out.len() || !more || count == 0 {
                break;
            }
        }
        Some((stored, consumed))
    }

    /// 기다리지 않는 읽기: 칸 `slot` 에 받아 둔 덩어리에 있으면 바로, 없으면 [`AHEAD`] 바이트 덩어리를 IO 코어에 걸고 `None` (MSX 는 디스크 바쁨으로 보고 다시 물음)
    fn nb_read(&mut self, slot: usize, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        let media = self.storage().media_gen();
        ahead_check_media(media);
        let r = self.nb_read_inner(slot, path, off, buf);
        // 같은 읽기가 계속 `None`(대기열 가득·읽기 결과 칸 부족)이면 [`WAIT_SECS`] 뒤 실패로 끝낸다 — 영상이 오류 없이 영원히 서지 않게
        let hz = self.tsc_hz.max(1);
        if ahead(slot).stalled(r.is_none(), off, hal::time::tsc(), hz, hz * WAIT_SECS) {
            self.timeouts += 1;
            return Some(false);
        }
        r
    }

    fn nb_read_inner(&mut self, slot: usize, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
        if buf.is_empty() {
            return Some(true);
        }
        if !self.storage().stick_present() {
            return Some(false);
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return Some(false);
        };
        let pbytes = p.as_bytes();
        if slot == VHD {
            return self.vhd_ring(path, p, off, buf);
        }
        if slot == VID_DRAW {
            return self.vid_ring(path, p, off, buf);
        }
        // 걸어 둔 요청이 있으면 큐를 한 번 훑어 받는다 (남의 완료는 임자에게)
        if ahead(slot).tag != 0 {
            let st = self.st;
            // SAFETY: `storage()` 와 같은 이유
            let c = unsafe { &mut *st }.client();
            while let Some(d) = c.poll(self.scratch) {
                route(&d, self.scratch, &mut StaticSinks);
                if ahead(slot).tag == 0 {
                    break;
                }
            }
        }
        let timeout = self.tsc_hz * WAIT_SECS;
        match ahead(slot).look(pbytes.as_ref(), off, buf, hal::time::tsc(), timeout) {
            Look::Hit => Some(true),
            Look::Fail => {
                self.timeouts += 1;
                Some(false)
            }
            Look::Pending => None,
            Look::Straddle => Some(UsbHost::read_at(self, path, off, buf)), // 덩어리 경계를 걸치는 읽기(섹터 읽기에는 없음)는 예전처럼
            Look::Request(start) => {
                let tag = self.next_tag();
                match self.storage().client().read(tag, p, u64::from(start), AHEAD) {
                    Ok(()) => {
                        self.reqs += 1;
                        ahead(slot).requested(tag, pbytes, start, hal::time::tsc());
                        None
                    }
                    Err(io_svc::PostError::Busy) => None, // 대기열이 참 — 다음에 (끝없으면 `nb_read` 가 시간으로 끊음)
                    Err(_) => Some(false),
                }
            }
        }
    }

    /// 가상 하드 섹터 읽기: 칸 [`RING`] 개 묶음에 지금 덩어리와 다음 덩어리 [`PRE`] 개를 쥔다. MSX 가 같은 파일을 앞으로 이어서 읽으면(`Seq`) 다음 덩어리들을
    /// 미리 IO 코어에 걸어 두어, 덩어리 경계를 넘을 때 MSX 가 USB 를 기다리지 않게 한다 (2026-12-20 실기: 영상 `LASTXMAS.mv2` 를 하드로 읽다 한 덩어리마다 프레임 8~10 개가 섰음)
    fn vhd_ring(&mut self, path: &[u8], p: &str, off: u32, buf: &mut [u8]) -> Option<bool> {
        use shell::usbahead::{path_key, ring_hit, ring_owner, ring_victim};
        let pbytes = p.as_bytes();
        // 걸린 요청이 있으면 큐를 훑어 받는다 (남의 완료는 임자에게). 미리 건 덩어리의 완료도 여기서 칸에 들어감
        if aheads()[..RING].iter().any(|a| a.tag != 0) {
            let st = self.st;
            // SAFETY: `storage()` 와 같은 이유
            let c = unsafe { &mut *st }.client();
            while let Some(d) = c.poll(self.scratch) {
                route(&d, self.scratch, &mut StaticSinks);
                if aheads()[..RING].iter().all(|a| a.tag == 0) {
                    break;
                }
            }
        }
        let start = off - off % AHEAD as u32;
        let key = path_key(pbytes);
        if ring_hit(&aheads()[..RING], pbytes, off, buf).is_some() {
            self.vhd_follow(p, key, start);
            return Some(true);
        }
        let timeout = self.tsc_hz * WAIT_SECS;
        if let Some(i) = ring_owner(&aheads()[..RING], pbytes, start) {
            return match ahead(VHD + i).look(pbytes, off, buf, hal::time::tsc(), timeout) {
                Look::Hit => {
                    self.vhd_follow(p, key, start);
                    Some(true)
                }
                Look::Fail => {
                    self.timeouts += 1;
                    Some(false)
                }
                Look::Pending => None,
                Look::Straddle => Some(UsbHost::read_at(self, path, off, buf)),
                Look::Request(s) => self.vhd_post(i, p, s),
            };
        }
        if buf.len() > AHEAD || u64::from(off) + buf.len() as u64 > u64::from(start) + AHEAD as u64 {
            return Some(UsbHost::read_at(self, path, off, buf)); // 덩어리 경계를 걸치는 읽기(섹터 읽기에는 없음)는 예전처럼
        }
        let hi = start.saturating_add((PRE * AHEAD) as u32);
        let v = ring_victim(&aheads()[..RING], pbytes, start, hi, 0)?; // 쓸 칸이 없으면 기다림 (`nb_read` 가 시간으로 끊음)
        let r = self.vhd_post(v, p, start);
        self.vhd_follow(p, key, start);
        r
    }

    /// 영상 화면 읽기: 지금 덩어리를 답하고 앞의 덩어리들을 늘 미리 받아 둠 (한 번에 걸린 요청 2 개까지 — IO 코어의 읽기 결과 칸 3 개 중)
    fn vid_ring(&mut self, path: &[u8], p: &str, off: u32, buf: &mut [u8]) -> Option<bool> {
        use shell::usbahead::{plan_window, ring_hit, ring_owner};
        let pbytes = p.as_bytes();
        if aheads()[VID_RING..].iter().any(|a| a.tag != 0) {
            let st = self.st;
            // SAFETY: `storage()` 와 같은 이유
            let c = unsafe { &mut *st }.client();
            while let Some(d) = c.poll(self.scratch) {
                route(&d, self.scratch, &mut StaticSinks);
                if aheads()[VID_RING..].iter().all(|a| a.tag == 0) {
                    break;
                }
            }
        }
        let start = off - off % AHEAD as u32;
        if buf.len() > AHEAD || u64::from(off) + buf.len() as u64 > u64::from(start) + AHEAD as u64 {
            return Some(UsbHost::read_at(self, path, off, buf));
        }
        let mut answer = None;
        if ring_hit(&aheads()[VID_RING..], pbytes, off, buf).is_some() {
            answer = Some(true);
        } else if let Some(i) = ring_owner(&aheads()[VID_RING..], pbytes, start) {
            match ahead(VID_RING + i).look(pbytes, off, buf, hal::time::tsc(), self.tsc_hz * WAIT_SECS) {
                Look::Hit => answer = Some(true),
                Look::Fail => {
                    self.timeouts += 1;
                    return Some(false);
                }
                Look::Straddle => return Some(UsbHost::read_at(self, path, off, buf)),
                Look::Pending | Look::Request(_) => {}
            }
        }
        let mut plan = [(0usize, 0u32); 2];
        self.vid_at[self.vid_lane] = Some(start);
        let other = self.vid_at[1 - self.vid_lane];
        let n = plan_window(&aheads()[VID_RING..], pbytes, start, other, plan.len(), &mut plan);
        for &(i, s) in &plan[..n] {
            let tag = self.next_tag();
            match self.storage().client().read(tag, p, u64::from(s), AHEAD) {
                Ok(()) => {
                    self.reqs += 1;
                    ahead(VID_RING + i).requested(tag, pbytes, s, hal::time::tsc());
                }
                Err(io_svc::PostError::Busy) => break,
                Err(_) => return Some(answer.unwrap_or(false)),
            }
        }
        answer
    }

    /// 묶음 칸 `i` 에 덩어리 `start` 의 읽기를 IO 코어에 건다 (걸렸으면 `None` = 아직)
    fn vhd_post(&mut self, i: usize, p: &str, start: u32) -> Option<bool> {
        let tag = self.next_tag();
        match self.storage().client().read(tag, p, u64::from(start), AHEAD) {
            Ok(()) => {
                self.reqs += 1;
                ahead(VHD + i).requested(tag, p.as_bytes(), start, hal::time::tsc());
                None
            }
            Err(io_svc::PostError::Busy) => None, // 대기열이 참 — 다음에 (끝없으면 `nb_read` 가 시간으로 끊음)
            Err(_) => Some(false),
        }
    }

    /// MSX 가 덩어리 `start` 를 읽었다고 기록하고, 같은 파일을 앞으로 이어 읽는 중이면 다음 덩어리 [`PRE`] 개를 미리 건다 (파일 끝에서 잘린 덩어리 뒤는 안 걺)
    fn vhd_follow(&mut self, p: &str, key: u64, start: u32) {
        if !seq().note(key, start) {
            return;
        }
        let mut plan = [(0usize, 0u32); PRE];
        let n = shell::usbahead::plan_ahead(&aheads()[..RING], p.as_bytes(), start, &mut plan);
        for &(i, s) in &plan[..n] {
            if self.vhd_post(i, p, s) == Some(false) {
                break;
            }
            if ahead(VHD + i).tag == 0 {
                break; // 대기열이 참 — 나머지는 다음에
            }
        }
    }

    fn wfail(&mut self, code: u8) -> bool {
        self.werr = code;
        self.wr_fail += 1;
        false
    }

    /// 쓰기 완료를 기록하고 성공이면 `true`. 시간 초과(`None`)·실패 상태는 이유 번호로
    fn wdone(&mut self, d: Option<io_svc::Done>) -> bool {
        use msx_core::mmusb::{WERR_FULL, WERR_IO, WERR_PATH, WERR_UNSUPPORTED};
        let code = match d {
            Some(d) => match d.status {
                io_svc::status::OK => {
                    self.werr = 0;
                    self.wr_ok += 1;
                    return true;
                }
                io_svc::status::NO_SPACE => WERR_FULL,
                io_svc::status::NOT_FOUND | io_svc::status::BAD_REQUEST => WERR_PATH,
                io_svc::status::UNSUPPORTED => WERR_UNSUPPORTED,
                _ if io_boot::write_protected() => msx_core::mmusb::WERR_RO,
                _ => WERR_IO,
            },
            None => WERR_IO,
        };
        crate::bootlog::diag_warn(format_args!(
            "takeover-path write failed: {} -> reason {code}",
            d.map_or("timeout", |d| match d.status {
                io_svc::status::NOT_FOUND => "not found",
                io_svc::status::NO_SPACE => "no space",
                io_svc::status::BAD_REQUEST => "bad request",
                io_svc::status::UNSUPPORTED => "unsupported",
                _ => "device error",
            })
        ));
        self.wfail(code)
    }
}

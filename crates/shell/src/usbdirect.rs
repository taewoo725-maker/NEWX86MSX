// made in Kim.T.W. 수정일 : 2026-12-09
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
pub static STOLEN_ERR: AtomicU32 = AtomicU32::new(0);
pub static STOLEN_BYTES: AtomicU64 = AtomicU64::new(0);

/// 요청 하나를 기다리는 최대 시간 (초)
const WAIT_SECS: u64 = 2;

/// 기다리지 않는 읽기([`UsbHost::read_at_nb`], 가상 하드 볼륨)가 한 번에 앞당겨 읽는 크기
const AHEAD: usize = 32 << 10;

/// 기다리지 않는 읽기의 칸: 요청은 한 번에 하나. 받은 자료는 다음 요청이 받아질 때까지 그대로 둔다(같은 덩어리 안의 다음 섹터는 바로 답함).
/// 완료는 누가 큐에서 꺼내든 [`ahead_deliver`] 로 여기에 온다 (`UsbDirect` 자신·`StaticSinks`·`usbmenu::pump`)
struct Ahead {
    /// 걸어 둔 요청의 꼬리표 (0 = 없음)와 건 시각(TSC)
    tag: u32,
    t0: u64,
    /// 걸어 둔 요청(또는 받아 둔 자료)의 경로·시작
    path: [u8; io_svc::PATH_MAX],
    plen: usize,
    off: u32,
    /// 받아 둔 자료 (`have` 바이트, 파일 끝에서 짧음). `failed` = 받아 둔 것이 실패
    have: usize,
    failed: bool,
    buf: [u8; AHEAD],
}

/// 메인 코어 한 줄기에서만 만지는 칸 (기계가 프레임을 도는 중의 `UsbDirect`, 그 사이의 `pump`)
struct MainOnly<T>(core::cell::UnsafeCell<T>);
// SAFETY: 메인 코어 한 줄기에서만 순서대로 쓴다 (위 설명)
unsafe impl<T> Sync for MainOnly<T> {}

/// 받아 두는 칸 둘: [`VHD`] = 가상 하드 섹터 읽기, [`STREAM`] = 소리 흐름(MP3·WAV·FLAC 직접 재생). 따로 두어 서로 받은 덩어리를 밀어내지 않는다
const VHD: usize = 0;
const STREAM: usize = 1;

static AHEAD_BOX: MainOnly<[Ahead; 2]> = MainOnly(core::cell::UnsafeCell::new(
    [const {
        Ahead {
            tag: 0,
            t0: 0,
            path: [0; io_svc::PATH_MAX],
            plen: 0,
            off: 0,
            have: 0,
            failed: false,
            buf: [0; AHEAD],
        }
    }; 2],
));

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

/// 쓰기·지우기를 맡기면 앞당겨 읽어 둔 덩어리는 낡았을 수 있다 — 버리고, 걸어 둔 읽기의 답도 버린다(차례로 처리되니 다음 읽기는 새 내용)
fn ahead_forget() {
    for a in aheads().iter_mut() {
        a.tag = 0;
        a.have = 0;
        a.plen = 0;
        a.failed = false;
    }
}

fn aheads() -> &'static mut [Ahead; 2] {
    // SAFETY: `MainOnly` 의 약속 — 메인 코어 한 줄기에서, 이 함수가 준 참조를 쥔 채로 다시 부르지 않는다
    unsafe { &mut *AHEAD_BOX.0.get() }
}

fn ahead(slot: usize) -> &'static mut Ahead {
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
    let Some(a) = aheads().iter_mut().find(|a| a.tag != 0 && a.tag == d.tag) else {
        return;
    };
    a.tag = 0;
    let n = (d.value as usize).min(AHEAD).min(data.len());
    if d.status == io_svc::status::OK {
        a.buf[..n].copy_from_slice(&data[..n]);
        a.have = n;
        a.failed = false;
    } else {
        a.have = 0;
        a.failed = true;
    }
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
        let d = wait_done(c, self.scratch, tag, &mut StaticSinks, || {
            hal::time::tsc() > end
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
        let mut pb = [0u8; io_svc::PATH_MAX];
        let path = Self::svc_path(dir, &mut pb)?;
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
        if buf.len() > CH {
            return false;
        }
        let mut pb = [0u8; io_svc::PATH_MAX];
        let Some(p) = Self::svc_path(path, &mut pb) else {
            return false;
        };
        let len = buf.len();
        let Some(d) = self.call(|c, tag| c.read(tag, p, u64::from(off), len)) else {
            return false;
        };
        if d.status != io_svc::status::OK || d.value as usize != len {
            return false;
        }
        buf.copy_from_slice(&self.scratch[..len]);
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
    /// 기다리지 않는 읽기: 칸 `slot` 에 받아 둔 덩어리에 있으면 바로, 없으면 [`AHEAD`] 바이트 덩어리를 IO 코어에 걸고 `None` (MSX 는 디스크 바쁨으로 보고 다시 물음)
    fn nb_read(&mut self, slot: usize, path: &[u8], off: u32, buf: &mut [u8]) -> Option<bool> {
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
        let end = u64::from(off) + buf.len() as u64;
        let same = |a: &Ahead| a.path[..a.plen] == *pbytes;
        let covers = |a: &Ahead| same(a) && off >= a.off && end <= u64::from(a.off) + a.have as u64;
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
        let a = ahead(slot);
        if covers(a) {
            let s = (off - a.off) as usize;
            buf.copy_from_slice(&a.buf[s..s + buf.len()]);
            return Some(true);
        }
        if a.tag != 0 {
            if hal::time::tsc() > a.t0 + self.tsc_hz * WAIT_SECS {
                a.tag = 0; // 너무 오래 — 포기 (늦은 완료는 버려짐)
                self.timeouts += 1;
                return Some(false);
            }
            return None;
        }
        // 받아 둔 것이 바로 이 자리의 실패면 실패로 답하고 잊음 (다시 물으면 새로 요청)
        let start = off - off % AHEAD as u32;
        if a.failed && same(a) && a.off == start {
            a.failed = false;
            a.plen = 0;
            return Some(false);
        }
        if buf.len() > AHEAD || end > u64::from(start) + AHEAD as u64 {
            return Some(UsbHost::read_at(self, path, off, buf)); // 덩어리 경계를 걸치는 읽기(섹터 읽기에는 없음)는 예전처럼
        }
        let tag = self.next_tag();
        match self.storage().client().read(tag, p, u64::from(start), AHEAD) {
            Ok(()) => {
                self.reqs += 1;
                let a = ahead(slot);
                a.tag = tag;
                a.t0 = hal::time::tsc();
                a.path[..pbytes.len()].copy_from_slice(pbytes);
                a.plen = pbytes.len();
                a.off = start;
                a.have = 0;
                a.failed = false;
                None
            }
            Err(io_svc::PostError::Busy) => None, // 대기열이 참 — 다음에
            Err(_) => Some(false),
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

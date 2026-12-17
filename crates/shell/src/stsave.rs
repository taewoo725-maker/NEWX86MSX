// made in Kim.T.W. 수정일 : 2026-12-08
//! 상태 저장을 **MSX 를 멈추지 않고** 쓰기: 주 코어는 상태를 메모리에 담는 순간만 쓰고, 파일 쓰기는 넘겨받은 USB 면 IO 코어가,
//! 펌웨어 길(넘겨받지 못한 PC·코어 1 개)이면 프레임마다 한 조각씩 한다([`Vol::save_step`]).
//! 저장 중인 자료는 이 버퍼가 따로 쥐고 있어 다른 일(창·인쇄·불러오기)이 덮지 않는다.

use crate::usbmenu::{SaveRes, Vol};
use shell::wnote::What;
use hal::BspToken;

pub struct StSave {
    buf: &'static mut [u8],
    scratch: &'static mut [u8],
    path: [u8; 64],
    plen: usize,
    len: usize,
    off: usize,
    busy: bool,
    done: Option<SaveRes>,
    /// 결과 글을 이미 띄웠음
    told: bool,
    /// 지금 쓰는(쓴) 것이 상태가 아니라 화면 저장·녹음·녹화 파일
    capture: Option<What>,
    /// 방금 파일 쓰기를 뒤로 걸었음 ([`StSave::take_deferred`])
    deferred: bool,
}

impl StSave {
    pub fn new(t: &BspToken) -> Option<Self> {
        let buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)?;
        let scratch = hal::uefi::alloc_pages(t, io_boot::CH, false)?;
        Some(Self {
            buf,
            scratch,
            path: [0; 64],
            plen: 0,
            len: 0,
            off: 0,
            busy: false,
            done: None,
            told: false,
            capture: None,
            deferred: false,
        })
    }

    /// 아직 쓰는 중인가
    pub fn busy(&self) -> bool {
        self.busy
    }

    /// 쓰는(쓴) 파일 이름
    pub fn name(&self) -> &str {
        let p = core::str::from_utf8(&self.path[..self.plen]).unwrap_or("");
        p.rsplit('/').next().unwrap_or(p)
    }

    /// 상태를 담을 자리 (`busy` 가 아닐 때만 고침)
    pub fn buffer(&mut self) -> &mut [u8] {
        self.buf
    }

    /// 담아 둔 앞 `len` 바이트를 `path` 에 쓰기 시작한다
    pub fn start(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        path: &str,
        len: usize,
        frame: u64,
    ) -> Result<(), SaveRes> {
        let Some(p) = self.path.get_mut(..path.len()) else {
            return Err(SaveRes::Path);
        };
        p.copy_from_slice(path.as_bytes());
        (self.plen, self.len, self.off, self.done) = (path.len(), len, 0, None);
        self.told = false;
        self.capture = None;
        st.save_start(tsc_hz, path, &self.buf[..len], self.scratch)?;
        self.busy = true;
        let _ = frame;
        Ok(())
    }

    /// 화면 저장·녹음·녹화 파일을 뒤에서 쓴다 (끝을 기다리지 않아 MSX 가 안 선다). 앞의 저장이 아직이거나 걸 수 없으면 `false` — 부른 쪽이 바로 씀
    pub fn start_capture(
        &mut self,
        st: &mut dyn Vol,
        tsc_hz: u64,
        path: &str,
        data: &[u8],
        what: What,
    ) -> bool {
        // 이미 알린 화면·녹음 결과가 남아 있는 것은 덮어도 된다 (창 안에서는 가져가는 곳이 없음)
        if self.busy || (self.done.is_some() && !(self.told && self.capture.is_some())) {
            return false;
        }
        let Some(b) = self.buf.get_mut(..data.len()) else {
            return false;
        };
        b.copy_from_slice(data);
        if self.start(st, tsc_hz, path, data.len(), 0).is_err() {
            return false;
        }
        (self.capture, self.deferred) = (Some(what), true);
        true
    }

    /// 상태가 아닌 파일이면 그 종류
    pub fn capture(&self) -> Option<What> {
        self.capture
    }

    /// 방금 [`StSave::start_capture`] 로 걸었는가 (한 번만 `true`)
    pub fn take_deferred(&mut self) -> bool {
        core::mem::take(&mut self.deferred)
    }

    /// 한 걸음(프레임마다). 끝나면 결과를 [`StSave::take_done`] 이 가져간다
    pub fn step(&mut self, st: &mut dyn Vol, tsc_hz: u64, frame: u64) {
        if !self.busy {
            return;
        }
        let path = core::str::from_utf8(&self.path[..self.plen]).unwrap_or("");
        let Some(r) = st.save_step(path, &self.buf[..self.len], &mut self.off) else {
            return;
        };
        self.busy = false;
        self.done = Some(r);
        let _ = (tsc_hz, frame);
    }

    /// 끝난 결과를 한 번 가져간다
    pub fn take_done(&mut self) -> Option<SaveRes> {
        self.done.take()
    }

    /// 끝난 결과를 **한 번만** 알려 준다 (결과는 그대로 두어 본문이 [`StSave::take_done`] 으로 가져감)
    pub fn announce(&mut self) -> Option<SaveRes> {
        let r = self.done.filter(|_| !self.told)?;
        self.told = true;
        Some(r)
    }
}

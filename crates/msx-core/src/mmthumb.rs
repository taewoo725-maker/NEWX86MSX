// made in Kim.T.W. 수정일 : 2026-12-20
//! X86 Multimedia 영상 썸네일(작은 장면 그림) — 명령 02h EXTCAP·31h THUMB·32h THUMBGET·33h THUMBABORT (설계 `docs\X86MM_영상썸네일_명령_설계_20261220.md`, 구현 결과는 그 문서 끝).
//!
//! X86MV 가 `파일 + 위치(전체 길이의 n/256)` 를 주면 카트리지가 **재생으로 열지 않고** 그 근처 키프레임 한 장을 풀어 112×32 점, 점마다 밝기 4비트(1792 바이트)로 돌려준다.
//! 요청(31h)은 바로 돌아오고, 프레임 끝([`Thumb::step`], `MmVid::tick`)마다 **한 단계씩** 진행한다: 열기(표 읽기) → 찾기 → 해독(키프레임 한 장) → 줄이기.
//! 파일 읽기는 기다리지 않는 읽기(`vrd_nb`)이며 못 받았으면 같은 단계를 다음 프레임에 다시 한다:
//! - 열기는 읽기가 하나라도 아직이면 실패로 끝나므로 **처음부터 다시** 부르되, 받아 둔 덩어리는 [`Memo`](엔진의 샘플 읽기 칸 2 MiB 를 열기 동안 빌려 씀)가 기억해 다시 안 받는다.
//! - 해독은 엔진의 `soft_read` 가 켜져 있어 샘플 읽기가 아직이면 그 샘플을 버리지 않고 멈춰 두었다가 같은 호출로 이어 받는다.
//!
//! 남는 멈춤은 **키프레임 해독 한 번**(쪼갤 수 없음, 목록 화면 전용 — 재생 중에는 거절)과 코어 1개(기다리지 않는 읽기 없음) PC 의 읽기뿐이다. 후자는 EXTCAP bit1 로 알린다.
//! 썸네일이 쓰는 엔진 상태(열림·`set_raw`·`soft_read`)는 끝·취소·오류 어디서든 되돌린다. 재생 상태 변수(`opened`·`playing`…)·소리·VDP 는 건드리지 않는다.

use crate::mmplay::{Memo, Mp4Engine};
use crate::mmusb::{DiskFind, ROUTE_THUMB, UsbHost, usb_route};
use crate::mmvid::{VidDev, vrd_nb};
use crate::mp4info::{self, MP4E_DECODE, MP4E_NODECODER, MP4E_PROFILE, MP4E_READ, Mp4Read};

/// 그림 가로·세로 (점)
pub const TW: usize = 112;
pub const TH: usize = 32;
/// 그림 바이트 수 (한 바이트에 두 점, 왼쪽 점이 위 4비트)
pub const PIC_BYTES: usize = TW * TH / 2;
/// THUMBGET 이 25h 로 내는 바이트 수: 결과 코드 1 + 영상 길이(1/15초) 2 + 그림
pub const RES_BYTES: usize = 3 + PIC_BYTES;

/// 재생 중이라 바쁨 (31h 는 재생 중이 아닐 때만)
pub const ERR_PLAYING: u8 = 15;
/// 요청이 없었거나 취소됨
pub const ERR_NONE: u8 = 16;
/// 장면을 못 만듦 (키프레임에서 그림이 안 나옴)
pub const ERR_NOSCENE: u8 = 17;
/// 시간 초과
pub const ERR_TIMEOUT: u8 = 18;
const ERR_READ: u8 = MP4E_READ;
/// 디스크 파일을 못 읽음 / 가상 하드 폴더가 아님 (OPEN 과 같은 번호)
const ERR_DISK: u8 = 8;
const ERR_NOTVHD: u8 = 9;

/// 요청 한 번의 제한 시간 (ms) — 호스트 시계가 없으면 프레임 수로 센다
const TIMEOUT_MS: u32 = 20_000;
const TIMEOUT_TICKS: u32 = 1500;
/// 키프레임에서 그림이 안 나오면 한 걸음씩(시각 +80 ms, 순서 바꾸기로 그림이 늦게 나오는 영상을 위해) 더 시도하는 최대 횟수
const MAX_TRIES: u8 = 12;
const TRY_STEP_MS: u32 = 80;

/// EXTCAP 능력 비트
pub const CAP_THUMB: u8 = 1;
pub const CAP_SLOW: u8 = 2;
pub const CAP_CONTRAST: u8 = 4;
/// EXTCAP 규격 번호
pub const EXT_VER: u8 = 1;

const S_IDLE: u8 = 0;
const S_OPEN: u8 = 1;
const S_SEEK: u8 = 2;
const S_DEC: u8 = 3;
const S_SCALE: u8 = 4;

/// 걸려 있는 읽기가 없음을 뜻하는 표시 (`key`)
const NO_KEY: (u32, usize) = (0, 0);

/// 엔진이 부르는 읽기: 기다리지 않는 읽기로 받고, 아직이면 `pending`, 호스트가 실패를 답하면 `failed` 를 세운다
struct ThumbRd<'a> {
    host: &'a mut dyn UsbHost,
    path: &'a [u8],
    /// 지금 걸려 있는 읽기 (위치, 길이)와 이미 받은 바이트 수 — 같은 읽기를 다음 프레임에 다시 부르면 이어 받음
    key: &'a mut (u32, usize),
    done: &'a mut usize,
    pending: &'a mut bool,
    failed: &'a mut bool,
}

impl Mp4Read for ThumbRd<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        if *self.key != (off, buf.len()) {
            *self.key = (off, buf.len());
            *self.done = 0;
        }
        match vrd_nb(self.host, 0, self.path, off, buf, self.done) {
            Some(ok) => {
                *self.key = NO_KEY;
                *self.done = 0;
                if !ok {
                    *self.failed = true;
                }
                ok
            }
            None => {
                *self.pending = true;
                false
            }
        }
    }

    fn now_ms(&mut self) -> Option<u32> {
        self.host.now_ms()
    }
}

/// 썸네일 상자 (`MmVid` 안). 0 으로 채운 메모리도 "쉼" 상태로 유효하다.
pub struct Thumb {
    stage: u8,
    busy: bool,
    ready: bool,
    /// THUMBGET 으로 25h 를 읽는 중 / 아직 진행 중일 때 읽음 (오류 15 만 냄)
    getm: bool,
    get_busy: bool,
    get_pos: usize,
    /// THUMBGET 이 내는 결과 (코드·길이·그림)
    res: [u8; RES_BYTES],
    path: [u8; 1100],
    fsize: u32,
    /// 요청: 위치(전체 길이의 n/256)·플래그(bit0 레터박스, bit1 대비 자동 조정 끔)
    pos: u8,
    flags: u8,
    memo: Memo,
    key: (u32, usize),
    done: usize,
    len_ms: u32,
    key_t: u32,
    t_cur: u32,
    tries: u8,
    luma: [u8; TW * TH],
    /// 엔진을 열거나 `set_raw`·`soft_read` 를 건드렸음 — `reset` 이 지우지 않고 다음 틱·OPEN 이 되돌린다
    dirty: bool,
    t0: Option<u32>,
    ticks: u32,
    /// 시험판 길이 재기 (diag 전용 값이지만 필드는 같게 둔다 — 제품판에서는 쓰는 곳이 없어 최적화로 사라짐)
    stall_max: u32,
    dec_ms: u32,
    step_t0: Option<u32>,
    in_dec: bool,
    rec_pending: bool,
    last_code: u8,
}

impl Thumb {
    pub const fn new() -> Self {
        Self {
            stage: S_IDLE,
            busy: false,
            ready: false,
            getm: false,
            get_busy: false,
            get_pos: 0,
            res: [0; RES_BYTES],
            path: [0; 1100],
            fsize: 0,
            pos: 0,
            flags: 0,
            memo: Memo::new(),
            key: NO_KEY,
            done: 0,
            len_ms: 0,
            key_t: 0,
            t_cur: 0,
            tries: 0,
            luma: [0; TW * TH],
            dirty: false,
            t0: None,
            ticks: 0,
            stall_max: 0,
            dec_ms: 0,
            step_t0: None,
            in_dec: false,
            rec_pending: false,
            last_code: 0,
        }
    }

    /// 전원 투입·리셋·상태 불러온 뒤: 진행 중인 요청을 버림 (엔진 되돌리기는 `dirty` 로 미뤄 다음 틱·OPEN 이 함)
    pub fn reset(&mut self) {
        let dirty = self.dirty;
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = false;
        self.getm = false;
        self.get_busy = false;
        self.get_pos = 0;
        self.set_result(ERR_NONE, 0);
        self.path.fill(0);
        self.fsize = 0;
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
        self.rec_pending = false;
        self.dirty = dirty;
    }

    /// 24h 읽기의 bit0(바쁨)·bit7(결과 준비됨)
    pub fn status(&self) -> u8 {
        u8::from(self.busy) | if self.ready { 0x80 } else { 0 }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// 25h 를 THUMBGET 결과로 읽는 중인가
    pub fn getting(&self) -> bool {
        self.getm
    }

    /// 다른 명령이 왔으면 THUMBGET 읽기를 끝냄
    pub fn end_get(&mut self) {
        self.getm = false;
    }

    /// THUMBGET(32h): 결과를 처음부터 읽기 시작. 결과 준비됨 비트는 꺼진다. 아직 진행 중이면 오류 15 만 내고 비트는 그대로
    pub fn get_begin(&mut self) {
        self.getm = true;
        self.get_pos = 0;
        self.get_busy = self.busy;
        if !self.busy {
            self.ready = false;
        }
    }

    /// THUMBGET 으로 25h 에서 다음 바이트
    pub fn get_byte(&mut self) -> u8 {
        let i = self.get_pos;
        if i >= RES_BYTES {
            return 0;
        }
        self.get_pos += 1;
        if self.get_busy {
            return if i == 0 { ERR_PLAYING } else { 0 };
        }
        self.res[i]
    }

    /// 결과 한 건을 채움: `code` 0 이면 그림은 `luma`·`rows` 에서
    fn set_result(&mut self, code: u8, len15: u16) {
        self.res.fill(0);
        self.res[0] = code;
        self.res[1] = len15 as u8;
        self.res[2] = (len15 >> 8) as u8;
        self.last_code = code;
    }

    /// 재생 중이라 거절 (엔진을 건드리지 않음)
    pub fn reject_playing(&mut self) {
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = true;
        self.set_result(ERR_PLAYING, 0);
    }

    /// 엔진에 남긴 것(열림·`set_raw`·`soft_read`)을 되돌림
    fn sweep(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        if self.dirty
            && let Some(e) = eng
        {
            e.close();
            e.set_raw(false);
            e.set_soft_read(false);
            self.dirty = false;
        }
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
    }

    /// 취소 (OPEN·STOP·RESET·THUMBABORT·새 THUMB): 진행 중인 것을 버리고 엔진을 되돌림. 결과는 "없음/취소됨"(16), 준비됨 비트는 꺼짐
    pub fn cancel(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = false;
        self.rec_pending = false;
        self.sweep(eng);
        self.set_result(ERR_NONE, 0);
    }

    /// OPEN·STOP 이 옴: 진행 중이면 취소(결과 16), 아니면 엔진에 남은 것만 되돌림 — 이미 끝나 읽기를 기다리는 결과는 지우지 않는다
    pub fn interrupt(&mut self, eng: Option<&mut (dyn Mp4Engine + '_)>) {
        if self.busy {
            self.cancel(eng);
        } else {
            self.sweep(eng);
        }
    }

    /// 끝냄 (성공 `code` 0 이면 `luma` 를 그림으로): 엔진을 되돌리고 준비됨
    fn finish(&mut self, code: u8, rows: (u32, u32), eng: Option<&mut (dyn Mp4Engine + '_)>) {
        let len15 = (u64::from(self.len_ms) * 15 / 1000).min(65535) as u16;
        self.sweep(eng);
        self.stage = S_IDLE;
        self.busy = false;
        self.ready = true;
        if code == 0 {
            self.set_result(0, len15);
            let flags = self.flags;
            let (luma, out) = (&self.luma, &mut self.res[3..]);
            pack(luma, rows, flags, out);
        } else {
            self.set_result(code, 0);
        }
        self.rec_pending = true;
    }

    /// 새 요청 (31h): 인자 6바이트 = f(2, OPEN 과 같음) + it(2) + 위치(1) + 플래그(1).
    /// 경로는 **요청 때** 정한다(그 뒤 LIST 가 바뀌어도 이 요청의 항목이 그대로). 디스크 파일은 `disk` = (드라이브, SETPATH 로 받은 경로) — `None` 이면 오류 8.
    /// 오류는 바로 결과로(준비됨). 이미 하는 중이면 옛 것을 버리고 이것으로
    pub fn start(&mut self, dev: &mut VidDev<'_, '_>, disk: Option<(u8, &[u8])>, args: &[u8; 6]) {
        self.cancel(dev.mp4.as_deref_mut());
        let f = u16::from(args[0]) | u16::from(args[1]) << 8;
        let it = usize::from(args[2]) | usize::from(args[3]) << 8;
        self.pos = args[4];
        self.flags = args[5];
        self.len_ms = 0;
        let fail = |t: &mut Self, code: u8| {
            t.ready = true;
            t.set_result(code, 0);
        };
        if dev.mp4.is_none() {
            fail(self, MP4E_NODECODER);
            return;
        }
        if f == 0xFFFD {
            let Some((drv, dp)) = disk.filter(|_| dev.host.has_disk()) else {
                fail(self, ERR_DISK);
                return;
            };
            match dev.host.disk_find(usize::from(drv), dp, &mut self.path) {
                DiskFind::Host(_, sz) => self.fsize = sz,
                DiskFind::Missing => {
                    fail(self, ERR_DISK);
                    return;
                }
                DiskFind::NotVhd => {
                    fail(self, ERR_NOTVHD);
                    return;
                }
            }
        } else if f == 0xFFFF {
            if !dev.avail {
                fail(self, ERR_READ);
                return;
            }
            let sep = dev.host.sep();
            let Some(sz) = dev.usb.entry_file(it, sep, &mut self.path) else {
                fail(self, ERR_READ);
                return;
            };
            self.fsize = sz;
        } else {
            fail(self, ERR_READ);
            return;
        }
        self.busy = true;
        self.stage = S_OPEN;
        self.memo.clear();
        self.key = NO_KEY;
        self.done = 0;
        self.ticks = 0;
        self.stall_max = 0;
        self.dec_ms = 0;
        self.t0 = dev.host.now_ms();
    }

    /// 프레임 끝마다 한 단계. 쉬는 중이면 엔진에 남은 것만 되돌림 (재생 중에는 부르지 않는다)
    pub fn step(&mut self, dev: &mut VidDev<'_, '_>) {
        if !self.busy {
            if self.dirty {
                self.sweep(dev.mp4.as_deref_mut());
            }
            return;
        }
        usb_route(ROUTE_THUMB); // 시험판 길 이름표
        self.step_t0 = dev.host.now_ms();
        self.ticks += 1;
        self.in_dec = false;
        let late = match (self.t0, self.step_t0) {
            (Some(a), Some(b)) => b.wrapping_sub(a) >= TIMEOUT_MS,
            _ => self.ticks >= TIMEOUT_TICKS,
        };
        if late {
            self.finish(ERR_TIMEOUT, (0, 0), dev.mp4.as_deref_mut());
        } else {
            self.one(dev);
        }
        usb_route(0);
        if let (Some(a), Some(b)) = (self.step_t0, dev.host.now_ms()) {
            let d = b.wrapping_sub(a);
            self.stall_max = self.stall_max.max(d);
            if self.in_dec {
                self.dec_ms += d;
            }
        }
        if self.rec_pending {
            self.rec_pending = false;
            #[cfg(feature = "usb-route")]
            {
                let total = match (self.t0, dev.host.now_ms()) {
                    (Some(a), Some(b)) => b.wrapping_sub(a),
                    _ => 0,
                };
                diag::record(total, self.stall_max, self.dec_ms, self.ticks, self.last_code);
            }
        }
    }

    fn one(&mut self, dev: &mut VidDev<'_, '_>) {
        let host: &mut dyn UsbHost = &mut *dev.host;
        let Some(eng) = dev.mp4.as_deref_mut() else {
            self.finish(MP4E_NODECODER, (0, 0), None);
            return;
        };
        let (mut pend, mut fail) = (false, false);
        match self.stage {
            S_OPEN => {
                self.dirty = true;
                let e = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    eng.open_memo(&mut rd, &mut self.memo, self.fsize, 5, 192, 0, 0, 0)
                };
                if e == 0 {
                    self.memo.clear(); // 빌린 칸을 이제 해독이 씀
                    eng.set_raw(true);
                    eng.set_soft_read(true);
                    self.len_ms = eng.len_ms();
                    self.stage = S_SEEK;
                    return;
                }
                if pend && !fail {
                    return; // 읽기가 아직 — 다음 프레임에 열기를 처음부터 (받은 덩어리는 기억됨)
                }
                let code = if fail {
                    ERR_READ
                } else if e == MP4E_PROFILE {
                    mp4info::lim_error_from_why(eng.why())
                } else {
                    e
                };
                self.finish(code, (0, 0), Some(eng));
            }
            S_SEEK => {
                let t = (u64::from(self.len_ms) * u64::from(self.pos) / 256) as u32;
                let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                self.key_t = eng.seek(&mut rd, t);
                self.t_cur = self.key_t;
                self.tries = 0;
                self.stage = S_DEC;
            }
            S_DEC => {
                self.in_dec = true;
                let r = {
                    let mut rd = ThumbRd { host, path: &self.path, key: &mut self.key, done: &mut self.done, pending: &mut pend, failed: &mut fail };
                    eng.frame(&mut rd, self.t_cur, 0)
                };
                if r > 0 {
                    self.stage = S_SCALE;
                    return;
                }
                if fail {
                    self.finish(ERR_READ, (0, 0), Some(eng));
                    return;
                }
                if pend {
                    return; // 샘플 읽기가 아직 — 같은 호출을 다음 프레임에 (엔진이 그 샘플에서 멈춰 있음)
                }
                self.tries += 1;
                if r < 0 || self.tries > MAX_TRIES {
                    self.finish(ERR_NOSCENE, (0, 0), Some(eng));
                } else {
                    self.t_cur = self.key_t + TRY_STEP_MS * u32::from(self.tries);
                }
            }
            S_SCALE => {
                let letterbox = self.flags & 1 != 0;
                match eng.luma_thumb(&mut self.luma, TW as u32, TH as u32, letterbox) {
                    Some(rows) => self.finish(0, rows, Some(eng)),
                    None => self.finish(ERR_NOSCENE, (0, 0), Some(eng)),
                }
            }
            _ => self.finish(MP4E_DECODE, (0, 0), Some(eng)),
        }
    }
}

impl Default for Thumb {
    fn default() -> Self {
        Self::new()
    }
}

/// 밝기 면(점마다 0~255, 112×32) → 4비트 그림 1792 바이트. `rows` = 그림이 있는 줄 범위(레터박스 밖은 0 = 검정).
/// 대비 자동 조정(플래그 bit1 이 0): 그림 영역의 밝기 분포에서 아래 2 %·위 2 % 를 잘라 0~15 로 늘림(밝기 차가 24 미만인 평평한 장면은 늘리지 않음). 끔이면 영상 밝기 범위(16~235)를 0~15 로 그대로
pub fn pack(luma: &[u8], rows: (u32, u32), flags: u8, out: &mut [u8]) {
    let (r0, r1) = (rows.0 as usize, (rows.1 as usize).min(TH));
    let mut hist = [0u16; 256];
    for &v in &luma[r0 * TW..r1 * TW] {
        hist[usize::from(v)] += 1;
    }
    let n = ((r1 - r0) * TW) as u32;
    let pct = |p: u32| -> u8 {
        let want = (n * p / 100).max(1);
        let mut acc = 0u32;
        for (i, &c) in hist.iter().enumerate() {
            acc += u32::from(c);
            if acc >= want {
                return i as u8;
            }
        }
        255
    };
    let (lo, hi) = if flags & 2 == 0 { (u32::from(pct(2)), u32::from(pct(98))) } else { (0, 0) };
    let stretch = hi >= lo + 24;
    out[..PIC_BYTES].fill(0);
    for y in r0..r1 {
        for x in 0..TW {
            let v = u32::from(luma[y * TW + x]);
            let v8 = if stretch { (v.clamp(lo, hi) - lo) * 255 / (hi - lo) } else { (v.clamp(16, 235) - 16) * 255 / 219 };
            let v4 = ((v8 * 15 + 127) / 255) as u8;
            let p = y * TW + x;
            if p & 1 == 0 {
                out[p / 2] |= v4 << 4;
            } else {
                out[p / 2] |= v4;
            }
        }
    }
}

/// 시험판(`diag`)에서 요청 한 건의 총 시간·MSX 가 멈춘 시간을 재어 두는 곳 — `shell` 의 부팅 기록이 한 줄로 적는다
// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨
#[cfg(feature = "usb-route")]
pub mod diag {
    use core::sync::atomic::{AtomicU32, Ordering};

    static SEQ: AtomicU32 = AtomicU32::new(0);
    static SAID: AtomicU32 = AtomicU32::new(0);
    static TOTAL_MS: AtomicU32 = AtomicU32::new(0);
    static STALL_MS: AtomicU32 = AtomicU32::new(0);
    static DEC_MS: AtomicU32 = AtomicU32::new(0);
    static TICKS: AtomicU32 = AtomicU32::new(0);
    static CODE: AtomicU32 = AtomicU32::new(0);

    /// 한 요청의 결과: 총 시간(ms)·한 걸음에 MSX 가 멈춘 가장 긴 시간(ms)·해독 걸음들의 합(ms)·걸린 프레임 수·결과 코드
    #[derive(Clone, Copy, Debug)]
    pub struct Rec {
        pub n: u32,
        pub total_ms: u32,
        pub stall_ms: u32,
        pub dec_ms: u32,
        pub ticks: u32,
        pub code: u8,
    }

    pub(super) fn record(total_ms: u32, stall_ms: u32, dec_ms: u32, ticks: u32, code: u8) {
        TOTAL_MS.store(total_ms, Ordering::Relaxed);
        STALL_MS.store(stall_ms, Ordering::Relaxed);
        DEC_MS.store(dec_ms, Ordering::Relaxed);
        TICKS.store(ticks, Ordering::Relaxed);
        CODE.store(u32::from(code), Ordering::Relaxed);
        SEQ.fetch_add(1, Ordering::Release);
    }

    /// 아직 안 적은 마지막 요청 결과 (없으면 `None`)
    pub fn take() -> Option<Rec> {
        let n = SEQ.load(Ordering::Acquire);
        if n == SAID.load(Ordering::Relaxed) {
            return None;
        }
        SAID.store(n, Ordering::Relaxed);
        Some(Rec {
            n,
            total_ms: TOTAL_MS.load(Ordering::Relaxed),
            stall_ms: STALL_MS.load(Ordering::Relaxed),
            dec_ms: DEC_MS.load(Ordering::Relaxed),
            ticks: TICKS.load(Ordering::Relaxed),
            code: CODE.load(Ordering::Relaxed) as u8,
        })
    }
}

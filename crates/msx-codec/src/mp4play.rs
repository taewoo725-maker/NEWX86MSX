// made in Kim.T.W. 수정일 : 2026-12-30
//! MP4 재생기 (9.0.23 `mp4play.c` 의 영상 쪽): 표 읽기(샘플 크기·위치·시각·키프레임) → H.264 해독([`H264Dec`] 로 부름) → MSX 비트맵([`crate::mp4conv`]).
//! 열기·찾기·프레임 고르기(1초 넘게 뒤처지면 키프레임으로 건너뜀, 최대 fps 제한)를 9.0.23 과 같은 규칙으로 옮겼다.
//! H.264 해독기는 이 모듈이 모른다: Baseline 은 `h264bsd` 이식([`H264Dec`] 구현), Main/High 는 OpenH264 이식([`crate::oh264`])을 [`H264Dec`] 의 `open_oh` 계열 메서드로 부른다
//! (9.0.23 `mp4play.c` 의 `P.oh` 가지: 그림이 늦게 나오므로 `lag_ms` 만큼 미리 해독, 건너뛸 때 `flush` 로 비움, 그림은 `oh_take` 로 I420 복사).
//! `open_oh` 를 안 만든 해독기(기본 구현)로 Main/High 를 열면 "해독기를 못 엶"(이유 5 → 오류 14). AVI 의 MJPEG 는 [`crate::jpegdec`] 로 이 모듈이 직접 풀고, MPEG-4 Part 2(XviD·DivX)는 [`H264Dec::open_m4v`] 로 부른다 (그림 꺼내기·비우기는 `oh_take`·`flush_pic`·`restart_oh` 를 같이 씀).

#![allow(clippy::needless_range_loop, clippy::manual_checked_ops)] // 9.0.23 C 의 반복 모양을 그대로 따름

use crate::mkv;
use crate::mp4conv::{Conv, Duo, Pic};
use crate::hipic;
use msx_types::Rgb32;
use crate::mp4info::{self, MP4E_NONE, MP4E_PROFILE, MP4E_READ, MP4E_SCREEN, MP4E_TOOLONG, MP4E_VCODEC, Mp4Info, Mp4Read};

/// 한 샘플 최대 크기 (8.0.140: 1080p 키프레임)
pub const MAXSMP: u32 = 2 << 20;
/// 고정 표 용량 (샘플 수). 30장/초로 9.7 시간 — 262,144 로는 3.5 시간짜리(379,184 장) 영상이 안 열렸음
pub const MAXS: usize = 1 << 20;
/// `decode_sample` 이 "읽기가 아직" 으로 돌려주는 값 (`soft_read` 가 켜졌을 때만)
const SOFT_WAIT: i32 = -2;
/// MKV: 그림 순서(B 프레임)를 풀어 해독 시각을 정할 때 앞을 내다보는 프레임 수
const MKV_AHEAD: u32 = 24;
/// 뒤의 키프레임을 찾아 5 초씩 더 멀리 가 보는 횟수 ([`Player::seek_ahead`])
const MKV_AHEAD_TRIES: u32 = 12;

/// 읽기 기억의 덩어리 크기·칸 수: 한 덩어리 32 KiB × 128칸 = 4 MiB (썸네일은 샘플 읽기 칸과 NAL 칸 2 MiB 씩을 열기 동안 빌려 씀).
/// 2 MiB 로는 3.5 시간짜리 영상(379,184 장)의 크기·위치 표가 다 안 들어가, 다시 열 때마다 앞의 것을 또 읽느라 썸네일이 끝나지 않았음 (2026-12-23)
pub const MEMO_CHUNK: usize = 32 << 10;
pub const MEMO_SLOTS: usize = 128;

/// 열기 읽기를 기억하는 표 (썸네일: 기다리지 않는 읽기가 한 번에 안 와서 열기를 처음부터 다시 부를 때, 이미 받은 덩어리를 다시 안 받게).
/// 덩어리 번호 `c`(= 파일 위치 / 32 KiB)는 아무 칸에나 들어가며 `tags[칸] = c + 1` (0 = 빔). 새 덩어리는 `next` 칸에 — 다 받은 뒤에야 다음 칸으로 넘어감(받는 중인 자료가 그 칸에 쌓이므로). 받은 자료는 [`Player::open_memo`] 가 빌려 주는 샘플 읽기 칸에 있다.
#[derive(Clone, Debug)]
pub struct Memo {
    pub tags: [u32; MEMO_SLOTS],
    next: usize,
}

impl Memo {
    pub const fn new() -> Self {
        Self { tags: [0; MEMO_SLOTS], next: 0 }
    }

    /// 모두 비움 (열기를 마쳤거나 새 요청: 빌린 칸을 해독이 다시 쓰므로)
    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

impl Default for Memo {
    fn default() -> Self {
        Self::new()
    }
}

/// `inner` 읽기를 덩어리로 받아 `arena` 에 기억하며 답하는 읽기 (결과 바이트는 `inner` 를 곧장 부를 때와 같다)
pub(crate) struct MemoRd<'a> {
    pub(crate) inner: &'a mut dyn Mp4Read,
    /// 기억 자리 두 토막 (둘째는 비어도 됨): 칸은 첫 토막부터 차례로
    pub(crate) arena: [&'a mut [u8]; 2],
    pub(crate) memo: &'a mut Memo,
    pub(crate) fsize: u32,
}

impl Mp4Read for MemoRd<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        if buf.is_empty() {
            return true;
        }
        let end = u64::from(off) + buf.len() as u64;
        if end > u64::from(self.fsize) {
            return false;
        }
        let first = (self.arena[0].len() / MEMO_CHUNK).min(MEMO_SLOTS);
        let slots = (first + self.arena[1].len() / MEMO_CHUNK).min(MEMO_SLOTS);
        if buf.len() > MEMO_CHUNK * slots.saturating_sub(1) {
            return self.inner.read(off, buf);
        }
        let mut pos = u64::from(off);
        let mut got = 0usize;
        while pos < end {
            let c = (pos / MEMO_CHUNK as u64) as u32;
            let known = self.memo.tags[..slots].iter().position(|&t| t == c + 1);
            let slot = known.unwrap_or(self.memo.next % slots);
            let (part, base) = if slot < first { (0, slot * MEMO_CHUNK) } else { (1, (slot - first) * MEMO_CHUNK) };
            if known.is_none() {
                self.memo.tags[slot] = 0;
                let cstart = c * MEMO_CHUNK as u32;
                let clen = (self.fsize - cstart).min(MEMO_CHUNK as u32) as usize;
                if !self.inner.read(cstart, &mut self.arena[part][base..base + clen]) {
                    return false;
                }
                self.memo.tags[slot] = c + 1;
                self.memo.next = (slot + 1) % slots;
            }
            let from = (pos % MEMO_CHUNK as u64) as usize;
            let n = (MEMO_CHUNK - from).min((end - pos) as usize);
            buf[got..got + n].copy_from_slice(&self.arena[part][base + from..base + from + n]);
            got += n;
            pos += n as u64;
        }
        true
    }

    fn now_ms(&mut self) -> Option<u32> {
        self.inner.now_ms()
    }
}

/// 해독기 한 걸음의 결과 (h264bsd `H264BSD_*` 중 이 모듈이 가리는 것)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecStatus {
    /// 그림이 하나 나옴 (`H264BSD_PIC_RDY`)
    PicRdy,
    /// 머리(SPS·PPS)를 받음 (`H264BSD_HDRS_RDY`)
    HdrsRdy,
    /// 보통 오류 (`H264BSD_ERROR`) — 건너뛰고 계속
    Error,
    /// 파라미터 세트 오류 (`H264BSD_PARAM_SET_ERROR`)
    ParamSetError,
    /// 메모리 모자람 (`H264BSD_MEMALLOC_ERROR`)
    MemAllocError,
    /// 그 밖 (`H264BSD_RDY` 등)
    Other,
}

/// H.264 해독기 (h264bsd 와 같은 부름 틀)
pub trait H264Dec {
    /// 해독기를 만들고 초기화. 실패하면 `false` (이유 6)
    fn init(&mut self) -> bool;
    /// 시작 코드(00 00 00 01)가 붙은 NAL 앞부분 `data` 를 해독 (에뮬레이션 방지 바이트를 제자리에서 지우므로 고칠 수 있는 칸). 돌려줌 = (결과, 쓴 바이트 수)
    fn decode(&mut self, data: &mut [u8]) -> (DecStatus, usize);
    /// 나온 그림을 모두 꺼내 마지막 것을 [`H264Dec::picture`] 로 보이게 한다. 하나도 없으면 `false`
    fn take_last_picture(&mut self) -> bool;
    /// 마지막으로 꺼낸 그림 (I420: Y 면 `mbw × mbh`, 이어서 U·V 면)
    fn picture(&self) -> &[u8];
    /// 그림 크기 (16점 단위 칸 수: 가로, 세로)
    fn mb_size(&self) -> (u32, u32);
    /// 자르기: (왼쪽, 가로, 위, 세로) — 자르기 표시가 있을 때만 `Some`
    fn cropping(&self) -> Option<(u32, u32, u32, u32)>;

    // ---- Main/High(OpenH264) 가지 — 기본 구현은 "없음" (9.0.23 `oh264_open/close/decode/flush` + `oh_take`) ----
    /// Main/High 해독기를 새로 연다 (`oh264_open`). 못 열면 `false` (이유 5). 열린 뒤 [`H264Dec::picture`] 는 [`H264Dec::oh_take`] 가 복사해 둔 I420 그림
    fn open_oh(&mut self) -> bool {
        false
    }
    /// Main/High 해독기를 닫는다 (`oh264_close`)
    fn close_oh(&mut self) {}
    /// 시작 코드(`00 00 00 01`)가 붙은 NAL 하나를 넣음 (`oh264_decode`): 1 = 그림 나옴, 0 = 안 나옴, -1 = 오류. `ts` = 샘플 번호
    fn decode_nal(&mut self, _nal: &[u8], _ts: u32) -> i32 {
        -1
    }
    /// 해독기 안에 남은 그림 하나를 꺼냄 (`oh264_flush`)
    fn flush_pic(&mut self) -> bool {
        false
    }
    /// 건너뛰기: 쥐고 있던 그림을 모두 버리고 다음 키프레임에서 새로 시작 ([`crate::oh264::Oh264::restart`])
    fn restart_oh(&mut self) {}
    /// MPEG-4 Part 2 해독기를 새로 엶 (`xvid` = AVI 에 적힌 종류가 XVID). 닫기는 [`H264Dec::close_oh`]
    fn open_m4v(&mut self, _xvid: bool) -> bool {
        false
    }
    /// MPEG-4 조각 하나를 풂: 보일 그림이 나왔으면 참 ([`H264Dec::oh_take`] 로 꺼냄)
    fn decode_m4v(&mut self, _data: &[u8]) -> bool {
        false
    }
    /// MPEG-4: 그림이 한 조각 늦게 나오는 파일인가
    fn m4v_lags(&self) -> bool {
        false
    }
    /// 방금 나온 그림의 `ts` (`Oh264Pic.ts`)
    fn oh_ts(&self) -> u32 {
        0
    }
    /// 방금 나온 그림을 I420 로 복사해 [`H264Dec::picture`] 에 둔다 (`oh_take`: 줄 간격 = 짝수로 맞춘 폭, 모자란 줄·열은 되풀이).
    /// 돌려줌 = (짝수 맞춘 폭, 높이, 보이는 폭, 높이). 크기가 한도를 넘으면 `None` (복사 안 함)
    fn oh_take(&mut self) -> Option<(u32, u32, u32, u32)> {
        None
    }
}

/// 작업 메모리 (호출 쪽이 잡아 빌려 줌). 표 용량 = `off.len()`
pub struct Bufs<'a> {
    pub off: &'a mut [u32],
    pub size: &'a mut [u32],
    pub dts: &'a mut [u32],
    /// 키프레임 비트 (길이 ≥ (용량 + 7) / 8 + 8)
    pub key: &'a mut [u8],
    /// 샘플 읽기 (≥ [`MAXSMP`])
    pub sbuf: &'a mut [u8],
    /// 시작 코드를 붙인 NAL 복사 (≥ [`MAXSMP`] + 4096). AVI(MJPEG)에서는 I420 그림 자리로도 쓴다 (≥ [`crate::jpegdec::OUT_BYTES`])
    pub nal: &'a mut [u8],
    /// JPEG 성분 면 (≥ [`crate::jpegdec::PLANES_BYTES`], 처음엔 0 — 호출 사이에 지우지 않는다: 9.0.23 은 정적 메모리)
    pub jpg: &'a mut [u8],
}

// `v9_conv.asm` 의 `v9_yuv2rgb` 한 점 식은 `msx_simd::scalar::yuv_to_rgb32_px` 로 옮김 (구조조정 P1 — SSE2·AVX2 판과 비트 일치)

fn be32(p: &[u8]) -> u32 {
    u32::from(p[0]) << 24 | u32::from(p[1]) << 16 | u32::from(p[2]) << 8 | u32::from(p[3])
}

/// 순서대로 읽기 (표를 256개씩 끊어서)
pub(crate) struct Seq {
    base: u32,
    pub(crate) cnt: u32,
    pub(crate) idx: u32,
    bn: u32,
    bi: u32,
    stride: u32,
    pub(crate) b: [u8; 2048],
}

impl Seq {
    pub(crate) fn new(base: u32, cnt: u32, stride: u32) -> Self {
        Self { base, cnt, idx: 0, bn: 0, bi: 0, stride, b: [0; 2048] }
    }

    /// 다음 항목 (끝·읽기 실패면 `None`) — 항목 위치를 돌려줌
    pub(crate) fn next(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> Option<usize> {
        if self.idx >= self.cnt {
            return None;
        }
        if self.bi >= self.bn {
            let per = 2048 / self.stride;
            let m = if self.cnt - self.idx < per { self.cnt - self.idx } else { per };
            let off = self.base.wrapping_add(self.idx.wrapping_mul(self.stride));
            let n = m * self.stride;
            if off > fsize || n > fsize - off || !rd.read(off, &mut self.b[..n as usize]) {
                return None;
            }
            self.bn = m;
            self.bi = 0;
        }
        let r = (self.bi * self.stride) as usize;
        self.bi += 1;
        self.idx += 1;
        Some(r)
    }
}

/// 재생기 상태
pub struct Player<'a, D: H264Dec> {
    b: Bufs<'a>,
    dec: D,
    conv: &'a mut Conv,
    fsize: u32,
    open: bool,
    n: u32,
    /// 열 때 읽은 정보 (`width`·`height` 는 자른 뒤 크기로 고침)
    pub mi: Mp4Info,
    len_size: u32,
    cur: u32,
    have_pic: bool,
    cw: u32,
    ch: u32,
    cl: u32,
    ct: u32,
    mbw: u32,
    mbh: u32,
    maxfps: u32,
    dropped: u32,
    shown_ms: u32,
    ended: bool,
    dur_ms: u32,
    why: i32,
    /// 마지막으로 만든 그림의 크기·팔레트 칸 수 (9.0.23 `Mp4Pic`)
    pub pic_scr: i32,
    /// AVI(MJPEG)로 열었음 (9.0.23 `P.mj`)
    mj: bool,
    /// 해독한 그림이 한 번이라도 있음 (9.0.23 `P.yuv != 0`)
    yuv_ok: bool,
    /// V9990 으로 내보내는 중: 화면 변환을 건너뜀 (9.0.23 `mp4p_raw`, 닫아도 안 지워짐)
    raw: bool,
    /// 빠른 화면 처리 (9.0.23 `mp4p_fast`, ini `Mp4Fast`)
    fast: bool,
    /// Main/High(OpenH264)로 열었음 (9.0.23 `P.oh`). MPEG-4 도 켬 (끝·건너뛰기 처리가 같음)
    oh: bool,
    /// AVI 의 MPEG-4 Part 2 로 열었음
    m4: bool,
    /// 그림 순서 바꾸기로 늦게 나오는 시간(ms) (`P.lag_ms`)
    lag_ms: u32,
    /// 이번 `frame` 호출에서 이 샘플 뒤에 더 해독할 샘플이 있음 (`P.later_in_window`)
    later_in_window: bool,
    /// 참조 안 되는 프레임 해독을 건너뛴 수 (`P.skipped`)
    skipped: u32,
    /// 참조 안 되는 프레임 해독 건너뛰기 켬 (9.0.23 `mp4p_skip_nonref`, ini `Mp4SkipNonRef`)
    skip_nonref: bool,
    /// 마지막으로 나온 그림의 샘플 번호 (`P.pic_sample`)
    pic_sample: u32,
    /// 썸네일(X86MM 31h)용: 샘플 읽기가 안 오면(기다리지 않는 읽기) 그 샘플을 건너뛰지 않고 `frame` 이 거기서 멈춰 다음 부름에 이어 읽음 (기본 꺼짐 — 재생은 읽기 실패 = 끝)
    soft_read: bool,
    /// `open_memo` 가 여는 동안만 켬: 열기 끝의 "첫 키프레임을 해독해 보기"를 건너뜀 (해독은 썸네일의 `frame` 몫 — 샘플 읽기 칸을 기억 칸으로 빌려 쓰는 동안 샘플을 읽지 않으려고)
    light_open: bool,
    /// MKV: 블록을 걸어가는 자리. `None` 이면 MKV 아님. 이때 `n` 은 시각까지 정해진 샘플 수, `mkv_raw` 는 표에 넣은 수
    mkv: Option<mkv::Walker>,
    mkv_head: mkv::Head,
    mkv_raw: u32,
    mkv_eof: bool,
    /// 읽기가 늦어 아직 못 한 탐색(ms) — `frame` 이 마저 함
    mkv_want: Option<u32>,
    /// 일꾼에 맡긴 해독: 이 샘플 번호 앞까지만 해독 (읽어 둔 것이 거기까지). 보통은 끝없음
    lim: u32,
    /// 화질 보정([`hipic::enhance`])을 놓는 자리, 켬, 마지막 그림이 거기 있음
    enh: Option<&'a mut [u8]>,
    enh_on: bool,
    enh_ok: bool,
}

impl<'a, D: H264Dec> Player<'a, D> {
    pub fn new(b: Bufs<'a>, dec: D, conv: &'a mut Conv) -> Self {
        Self {
            b,
            dec,
            conv,
            fsize: 0,
            open: false,
            n: 0,
            mi: Mp4Info::default(),
            len_size: 0,
            cur: 0,
            have_pic: false,
            cw: 0,
            ch: 0,
            cl: 0,
            ct: 0,
            mbw: 0,
            mbh: 0,
            maxfps: 0,
            dropped: 0,
            shown_ms: 0,
            ended: false,
            dur_ms: 0,
            why: 0,
            pic_scr: 0,
            mj: false,
            yuv_ok: false,
            raw: false,
            fast: false,
            oh: false,
            m4: false,
            lag_ms: 0,
            later_in_window: false,
            skipped: 0,
            skip_nonref: false,
            pic_sample: 0,
            soft_read: false,
            light_open: false, mkv: None, mkv_head: mkv::Head::default(), mkv_raw: 0, mkv_eof: false, mkv_want: None, lim: u32::MAX,
            enh: None,
            enh_on: false,
            enh_ok: false,
        }
    }

    /// 방금 나온 그림을 화질 보정 자리에 (꺼져 있거나 자리가 모자라면 안 함)
    fn enhance_now(&mut self) {
        let yuv: &[u8] = if self.mj { &*self.b.nal } else { self.dec.picture() };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        self.enh_ok = self.enh_on && self.enh.as_deref_mut().is_some_and(|e| hipic::enhance(&pic, e));
    }

    /// 화질 보정에 쓸 자리 (원본 그림 크기 이상이어야 보정됨)
    pub fn set_enhance_buf(&mut self, buf: &'a mut [u8]) {
        self.enh = Some(buf);
    }

    /// 화질 보정을 켜고 끔 (다음에 만드는 그림부터)
    pub fn set_enhance(&mut self, on: bool) {
        self.enh_on = on;
    }

    /// 마지막 그림을 원래 화질 그대로 `w`×`h` 점에 ([`hipic::scale_hi`] — MSX 그림 전체 자리, `full` 이면 [`hipic::scale_full`] — 화면 전체)
    pub fn hi_pic(&self, dst: &mut [u32], w: usize, h: usize, full: bool) -> bool {
        if !self.yuv_ok || self.cw == 0 || self.ch == 0 {
            return false;
        }
        let yuv: &[u8] = match &self.enh {
            Some(e) if self.enh_ok => e,
            _ if self.mj => &*self.b.nal,
            _ => self.dec.picture(),
        };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        if full {
            return hipic::scale_full(&pic, dst, w, h);
        }
        hipic::scale_hi(&pic, &self.conv.area(&pic), dst, w, h)
    }

    /// [`Player::hi_pic`] 의 V9990 그림(`v9` 점) 판
    pub fn hi_v9(&self, dst: &mut [u32], size: (usize, usize), v9: (u32, u32)) -> bool {
        if !self.yuv_ok || self.cw == 0 || self.ch == 0 {
            return false;
        }
        let yuv: &[u8] = match &self.enh {
            Some(e) if self.enh_ok => e,
            _ if self.mj => &*self.b.nal,
            _ => self.dec.picture(),
        };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        hipic::scale_v9(&pic, dst, size, v9)
    }

    /// V9990 그림(`w`×`h` 점)에서 영상이 놓이는 네모
    pub fn v9_box(&self, w: u32, h: u32) -> Option<(u32, u32, u32, u32)> {
        (self.yuv_ok && self.cw != 0 && self.ch != 0).then(|| hipic::box43(self.cw, self.ch, w, h))
    }

    /// 빠른 화면 처리를 켜고 끔 (9.0.23 `mp4p_fast`)
    pub fn set_fast(&mut self, fast: bool) {
        self.fast = fast;
    }

    /// 참조 안 되는 프레임의 해독 건너뛰기를 켜고 끔 (9.0.23 `mp4p_skip_nonref`, ini `Mp4SkipNonRef`; Main/High 에서만 쓰임)
    pub fn set_skip_nonref(&mut self, on: bool) {
        self.skip_nonref = on;
    }

    /// 썸네일용 "읽기가 안 오면 멈춰 두기"를 켜고 끔 ([`Player::soft_read`] 필드 설명). 닫아도 안 지워지므로 쓴 쪽이 끝에서 `false` 로 되돌린다
    pub fn set_soft_read(&mut self, on: bool) {
        self.soft_read = on;
    }

    /// 해독을 건너뛴 프레임 수 (9.0.23 `mp4p_skipped`)
    pub fn skipped(&self) -> u32 {
        self.skipped
    }

    /// 그림 순서 바꾸기로 늦게 나오는 시간(ms) — Main/High 에서 배운 값 (시험·진단)
    pub fn lag_ms(&self) -> u32 {
        self.lag_ms
    }

    /// V9990 출력 중 여부 (9.0.23 `mp4p_raw`)
    pub fn set_raw(&mut self, raw: bool) {
        self.raw = raw;
    }

    /// 마지막 해독 그림을 V9990 용 32비트 RGB(0x00RRGGBB)로 `dst`(줄 간격 `stride` 점, `dw`×`dh` 점)에 그린다. 화면 4:3 에 맞춰 비율을 지키고 남는 곳은 `fill` 색 띠.
    /// 돌려줌: 아직 그림이 없으면 `false` (9.0.23 `mp4p_rgb32`; YUV→RGB 는 `v9_conv.asm` 와 같은 정수식)
    pub fn rgb32(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32) -> bool {
        self.rgb32_par(dst, dw, dh, stride, quick, fill, None)
    }

    /// [`Player::rgb32`] 를 줄 띠 둘로 갈라 일꾼과 함께 (`duo` 가 `None` 이면 혼자 — 결과는 같음)
    #[allow(clippy::too_many_arguments)]
    pub fn rgb32_par(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32, duo: Option<&dyn Duo>) -> bool {
        if !self.yuv_ok || self.cw == 0 || self.ch == 0 || dw < 2 || dh < 2 {
            return false;
        }
        let yuv: &[u8] = match &self.enh {
            Some(e) if self.enh_ok => e,
            _ if self.mj => &*self.b.nal,
            _ => self.dec.picture(),
        };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        rgb32_pic_par(&pic, dst, dw as u32, dh as u32, stride, quick, fill, duo);
        true
    }

    /// 열기를 거절한 이유 번호(진단, 9.0.23 `mp4p_why`)
    pub fn why(&self) -> i32 {
        self.why
    }

    /// 마지막 해독 그림의 밝기 면(Y)만 `w`×`h` 점으로 줄여 `dst`(점마다 1바이트, 줄 우선, `w*h` 바이트 이상)에 쓴다 — 영상 썸네일용(X86MM 31h THUMB). 색 계산·화면 변환은 하지 않는다.
    /// 줄이기는 칸마다 원본 점들의 평균(상자 필터, 정수). `letterbox` 가 거짓이면 장면 전체를 늘려 채우고, 참이면 점이 가로 16:9 로 보인다고 보고(112×32) 원본 비율을 지켜 가운데에 놓고 남는 위·아래/좌·우는 0(검정).
    /// 돌려줌: 그림 영역의 줄 범위 `(첫 줄, 끝 줄 다음)` — 레터박스가 아니면 `(0, h)`. 그림이 아직 없으면 `None`
    pub fn luma_thumb(&self, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32)> {
        if !self.yuv_ok || self.cw == 0 || self.ch == 0 || w == 0 || h == 0 || dst.len() < (w * h) as usize {
            return None;
        }
        let yuv: &[u8] = if self.mj { &*self.b.nal } else { self.dec.picture() };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        Some(luma_box(&pic, dst, w, h, letterbox))
    }

    /// [`Player::luma_thumb`] 의 색 판: 칸마다 평균 RGB 3바이트(`dst` 는 `w*h*3` 이상). 돌려줌: 그림이 놓인 네모 (왼쪽, 위, 오른쪽 다음, 아래 다음)
    pub fn rgb_thumb(&self, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32, u32, u32)> {
        if !self.yuv_ok || self.cw == 0 || self.ch == 0 || w == 0 || h == 0 || dst.len() < (w * h * 3) as usize {
            return None;
        }
        let yuv: &[u8] = if self.mj { &*self.b.nal } else { self.dec.picture() };
        let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
        Some(rgb_box(&pic, dst, w, h, letterbox))
    }
}

/// [`Player::luma_thumb`] 의 몸통 (시험이 가짜 그림으로 직접 부름). `p.cw`·`p.ch` ≥ 1, `dst` ≥ `w*h`
/// 썸네일 칸 안에서 그림이 놓이는 자리: (왼쪽, 위, 너비, 높이)
fn thumb_place(p: &Pic<'_>, w: u32, h: u32, letterbox: bool) -> (u32, u32, u32, u32) {
    let (sw, sh) = (u64::from(p.cw), u64::from(p.ch));
    let (mut tw, mut th) = (w, h);
    if letterbox {
        // 점 가로세로비를 보정한 16:9 칸에 원본 비율로 맞춤
        if 9 * sw >= 16 * sh {
            th = (u64::from(h) * 16 * sh / (9 * sw)) as u32;
        } else {
            tw = (u64::from(w) * 9 * sw / (16 * sh)) as u32;
        }
        tw = tw.clamp(1, w);
        th = th.clamp(1, h);
    }
    ((w - tw) / 2, (h - th) / 2, tw, th)
}

/// 출력 `n` 칸 가운데 `i` 번째가 덮는 원본 범위 (원본은 `start` 부터 `len` 점, 1 점 이상)
fn span(i: u32, n: u32, start: u32, len: u32) -> (u32, u32) {
    let a = start + (u64::from(i) * u64::from(len) / u64::from(n)) as u32;
    let b = start + (u64::from(i + 1) * u64::from(len)).div_ceil(u64::from(n)) as u32;
    (a, b.clamp(a + 1, start + len))
}

/// 면 `s`(줄 `stride` 바이트, `rows` 줄)에서 네모 `x`·`y` 범위의 평균. 점이 없으면 `None`
fn plane_avg(s: &[u8], stride: u32, rows: u32, x: (u32, u32), y: (u32, u32)) -> Option<u8> {
    let (mut acc, mut n) = (0u32, 0u32);
    for sy in y.0..y.1.min(rows) {
        let base = (sy * stride) as usize;
        if let Some(r) = s.get(base + x.0 as usize..base + x.1.min(stride) as usize) {
            acc += r.iter().map(|&v| u32::from(v)).sum::<u32>();
            n += r.len() as u32;
        }
    }
    acc.checked_div(n).map(|v| v as u8)
}

pub(crate) fn luma_box(p: &Pic<'_>, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> (u32, u32) {
    let (ox, oy, tw, th) = thumb_place(p, w, h, letterbox);
    dst[..(w * h) as usize].fill(0);
    let luma = &p.yuv[..p.yuv.len().min((p.mbw * p.mbh) as usize)];
    for y in 0..th {
        let sy = span(y, th, p.ct, p.ch);
        for x in 0..tw {
            dst[((oy + y) * w + ox + x) as usize] = plane_avg(luma, p.mbw, p.mbh, span(x, tw, p.cl, p.cw), sy).unwrap_or(0);
        }
    }
    (oy, oy + th)
}

/// [`Player::rgb_thumb`] 의 몸통: 칸마다 Y·U·V 를 따로 평균 낸 뒤 한 번만 RGB 로 바꾼다. `p.cw`·`p.ch` ≥ 1, `dst` ≥ `w*h*3`
pub(crate) fn rgb_box(p: &Pic<'_>, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> (u32, u32, u32, u32) {
    let (ox, oy, tw, th) = thumb_place(p, w, h, letterbox);
    dst[..(w * h * 3) as usize].fill(0);
    let (cw, ch) = (p.mbw / 2, p.mbh / 2);
    let (yn, cn) = ((p.mbw * p.mbh) as usize, (cw * ch) as usize);
    let plane = |from: usize, n: usize| p.yuv.get(from..from + n).unwrap_or(&[]);
    let (py, pu, pv) = (plane(0, yn), plane(yn, cn), plane(yn + cn, cn));
    let half = |r: (u32, u32)| (r.0 / 2, r.1.div_ceil(2));
    for y in 0..th {
        let sy = span(y, th, p.ct, p.ch);
        for x in 0..tw {
            let sx = span(x, tw, p.cl, p.cw);
            let l = plane_avg(py, p.mbw, p.mbh, sx, sy).unwrap_or(16);
            let u = plane_avg(pu, cw, ch, half(sx), half(sy)).unwrap_or(128);
            let v = plane_avg(pv, cw, ch, half(sx), half(sy)).unwrap_or(128);
            let o = (((oy + y) * w + ox + x) * 3) as usize;
            crate::mp4conv::yuv_to_rgb(i32::from(l), i32::from(u), i32::from(v), p.ch >= 720, &mut dst[o..o + 3]);
        }
    }
    (ox, oy, ox + tw, oy + th)
}

pub(crate) use rgb32_body::rgb32_pic_par;

/// [`Player::rgb32`] 의 몸통을 뗀 곳 (시험이 여러 크기·자르기로 직접 부름)
mod rgb32_body {
    use crate::mp4conv::{Duo, Pic, split_rows};
    use msx_types::Rgb32;

    /// [`rgb32_pic`] 를 출력 줄 띠 둘로 갈라 일꾼과 함께 (`duo` 가 `None` 이면 혼자). 출력 줄은 서로 기대지 않으므로 결과는 같다
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn rgb32_pic_par(p: &Pic<'_>, dst: &mut [Rgb32], w: u32, h: u32, stride: usize, quick: bool, fill: Rgb32, duo: Option<&dyn Duo>) {
        let yuv = p.yuv;
        let (sw, sh) = (p.cw, p.ch);
        let (ox, oy, tw, th) = crate::hipic::box43(sw, sh, w, h);
        let hd = sh >= 720;
        let (mbw, mbh) = (p.mbw, p.mbh);
        let uo = (mbw * mbh) as usize;
        let vo = uo + (mbw / 2 * (mbh / 2)) as usize;
        let cwid = mbw / 2;
        let (sx_step, sy_step) = ((sw << 16) / tw, (sh << 16) / th);
        let mut nx = (((sx_step + 0xFFFF) >> 16) as i32).clamp(1, 3);
        let mut ny = (((sy_step + 0xFFFF) >> 16) as i32).clamp(1, 3);
        if quick {
            nx = nx.min(2);
            ny = ny.min(2);
        }
        let mut cx = [[0u16; 3]; 2048];
        for x in 0..tw.min(2048) {
            for i in 0..nx as u32 {
                let sx = p.cl + ((x * sx_step + (sx_step * (2 * i + 1)) / (2 * nx as u32)) >> 16);
                cx[x as usize][i as usize] = (if sx >= mbw { mbw - 1 } else { sx }) as u16;
            }
        }
        let cnt = nx * ny;
        let sh_cnt: i32 = match cnt {
            1 => 0,
            2 => 1,
            4 => 2,
            _ => -1,
        };
        let n = tw.min(2048) as usize;
        // 상자 평균의 "줄 먼저 더하기"(구조조정 P1): 줄마다 ny 줄을 열별로 먼저 더해 두고(`msx_simd::sum_rows_u8`) 가로로 nx 칸만 모은다.
        // 정수 합이라 더하는 순서만 바뀌고 값은 9.0.23 과 같다. 더할 열은 0..=가장 큰 표본 열 (원래 코드가 읽던 가장 먼 칸과 같음)
        const COLS: usize = 2056;
        let maxc = cx[..n].iter().flat_map(|c| c[..nx as usize].iter()).copied().max().unwrap_or(0) as usize;
        let (ly, lc) = (maxc + 1, (maxc >> 1) + 1);
        let rows = |base: &[usize; 3], len: usize| -> Option<[&[u8]; 3]> {
            let mut r: [&[u8]; 3] = [&[]; 3];
            for j in 0..ny as usize {
                r[j] = yuv.get(base[j]..base[j] + len)?;
            }
            Some(r)
        };
        // 줄 띠 분담: 출력 줄(`h` 줄: 위·아래 빈 띠는 `fill`, 가운데 `th` 줄이 그림)은 서로 기대지 않는다. 띠마다 작업 칸(`yb`·`col_y`…)을 따로 쓴다
        let cx = &cx;
        // 띠마다 작업 칸이 스택에 약 18 KB 라 두 띠(큰 스택을 가진 함께 하기 칸)까지만: 셋 이상은 펌웨어가 준 작은 일꾼 스택에서 돌 수 있음
        split_rows(duo, dst, stride, h as usize, sw.saturating_mul(sh), false, &|r0, rn, chunk| {
            let (mut yb, mut ub, mut vb) = ([0u8; 2056], [0u8; 2056], [0u8; 2056]);
            let (mut col_y, mut col_u, mut col_v) = ([0u16; COLS], [0u16; COLS], [0u16; COLS]);
            for r in 0..rn {
                chunk[r * stride..r * stride + w as usize].fill(fill);
                let row = r0 + r;
                if row < oy as usize || row >= (oy + th) as usize {
                    continue;
                }
                let y = (row - oy as usize) as u32;
                let (mut yr, mut ur, mut vr) = ([0usize; 3], [0usize; 3], [0usize; 3]);
                let sy0 = y * sy_step;
                for j in 0..ny as u32 {
                    let mut sy = p.ct + ((sy0 + (sy_step * (2 * j + 1)) / (2 * ny as u32)) >> 16);
                    if sy >= mbh {
                        sy = mbh - 1;
                    }
                    yr[j as usize] = (sy * mbw) as usize;
                    ur[j as usize] = uo + ((sy >> 1) * cwid) as usize;
                    vr[j as usize] = vo + ((sy >> 1) * cwid) as usize;
                }
                if nx == 1 && ny == 1 {
                    for x in 0..n {
                        let sx = usize::from(cx[x][0]);
                        yb[x] = yuv[yr[0] + sx];
                        ub[x] = yuv[ur[0] + (sx >> 1)];
                        vb[x] = yuv[vr[0] + (sx >> 1)];
                    }
                } else if let (Some(ry), Some(ru), Some(rv)) = (rows(&yr, ly), rows(&ur, lc), rows(&vr, lc))
                    && ly <= COLS
                    && lc <= COLS
                {
                    let nyu = ny as usize;
                    msx_simd::sum_rows_u8(&ry[..nyu], &mut col_y[..ly]);
                    msx_simd::sum_rows_u8(&ru[..nyu], &mut col_u[..lc]);
                    msx_simd::sum_rows_u8(&rv[..nyu], &mut col_v[..lc]);
                    for x in 0..n {
                        let (mut sy_acc, mut su, mut sv) = (0u32, 0u32, 0u32);
                        for &c in &cx[x][..nx as usize] {
                            let sx = usize::from(c);
                            sy_acc += u32::from(col_y[sx]);
                            su += u32::from(col_u[sx >> 1]);
                            sv += u32::from(col_v[sx >> 1]);
                        }
                        if sh_cnt >= 0 {
                            yb[x] = (sy_acc >> sh_cnt) as u8;
                            ub[x] = (su >> sh_cnt) as u8;
                            vb[x] = (sv >> sh_cnt) as u8;
                        } else {
                            yb[x] = (sy_acc / cnt as u32) as u8;
                            ub[x] = (su / cnt as u32) as u8;
                            vb[x] = (sv / cnt as u32) as u8;
                        }
                    }
                } else if nx == 2 && ny == 2 {
                    for x in 0..n {
                        let (a, b) = (usize::from(cx[x][0]), usize::from(cx[x][1]));
                        let (a2, b2) = (a >> 1, b >> 1);
                        let s = |r: [usize; 3], p: usize, q: usize| u32::from(yuv[r[0] + p]) + u32::from(yuv[r[0] + q]) + u32::from(yuv[r[1] + p]) + u32::from(yuv[r[1] + q]);
                        yb[x] = (s(yr, a, b) >> 2) as u8;
                        ub[x] = (s(ur, a2, b2) >> 2) as u8;
                        vb[x] = (s(vr, a2, b2) >> 2) as u8;
                    }
                } else {
                    for x in 0..n {
                        let (mut sy_acc, mut su, mut sv) = (0u32, 0u32, 0u32);
                        for j in 0..ny as usize {
                            for i in 0..nx as usize {
                                let sx = usize::from(cx[x][i]);
                                sy_acc += u32::from(yuv[yr[j] + sx]);
                                su += u32::from(yuv[ur[j] + (sx >> 1)]);
                                sv += u32::from(yuv[vr[j] + (sx >> 1)]);
                            }
                        }
                        if sh_cnt >= 0 {
                            yb[x] = (sy_acc >> sh_cnt) as u8;
                            ub[x] = (su >> sh_cnt) as u8;
                            vb[x] = (sv >> sh_cnt) as u8;
                        } else {
                            yb[x] = (sy_acc / cnt as u32) as u8;
                            ub[x] = (su / cnt as u32) as u8;
                            vb[x] = (sv / cnt as u32) as u8;
                        }
                    }
                }
                // YUV→RGB 는 `msx_simd` 커널 (9.0.23 은 8점 배수로 채워 `v9_yuv2rgb` 어셈을 부르고 앞 n 점만 씀 — 결과는 같음)
                let d = r * stride + ox as usize;
                msx_simd::yuv_to_rgb32(&yb[..n], &ub[..n], &vb[..n], &mut chunk[d..d + n], hd);
            }
        });
    }
}

impl<D: H264Dec> Player<'_, D> {

    fn pwhy(&mut self, n: i32) -> u8 {
        self.why = n;
        MP4E_PROFILE
    }

    /// 영상 길이(ms)
    pub fn len_ms(&self) -> u32 {
        self.dur_ms
    }

    pub fn fps100(&self) -> u32 {
        self.mi.fps100
    }

    pub fn ended(&self) -> bool {
        self.ended
    }

    pub fn dropped(&self) -> u32 {
        self.dropped
    }

    /// 샘플 수와 표 앞부분: 위치·크기·시각(ms)·키프레임 비트 (시험·진단)
    pub fn tables(&self) -> (&[u32], &[u32], &[u32], &[u8]) {
        let n = self.n as usize;
        (&self.b.off[..n], &self.b.size[..n], &self.b.dts[..n], &self.b.key[..n.div_ceil(8)])
    }

    /// 다음에 해독할 샘플 번호 (진단·시험)
    pub fn cur(&self) -> u32 {
        self.cur
    }

    /// 완성 그림과 팔레트 (`Conv` 가 가진 것)
    pub fn conv(&self) -> &Conv {
        self.conv
    }

    fn rdb(&mut self, off: u32, buf_len: usize) -> bool {
        // (읽은 곳은 호출 쪽이 정한 버퍼 — 여기서는 범위만 본다)
        off <= self.fsize && buf_len as u32 <= self.fsize - off
    }

    /// 표 만들기 (9.0.23 `build_tables`)
    fn build_tables(&mut self, rd: &mut dyn Mp4Read) -> u8 {
        let m = self.mi.clone();
        let mut h = [0u8; 16];
        if m.tb_stsz == 0 || m.tb_stsc == 0 || (m.tb_stco == 0 && m.tb_co64 == 0) || m.tb_stts == 0 || m.timescale == 0 {
            return MP4E_READ;
        }
        let fsize = self.fsize;
        macro_rules! rdb {
            ($off:expr, $n:expr) => {{
                let (o, n) = ($off, $n as u32);
                if o > fsize || n > fsize - o || !rd.read(o, &mut h[..n as usize]) { false } else { true }
            }};
        }
        if !rdb!(m.tb_stsz, 12) {
            return MP4E_READ;
        }
        let fixed = be32(&h[4..]);
        let n = be32(&h[8..]);
        if n == 0 {
            return MP4E_READ;
        }
        if n as usize > self.b.off.len() {
            return MP4E_TOOLONG; // 표 용량 초과 (긴 영상)
        }
        self.n = n;
        if fixed != 0 {
            for i in 0..n as usize {
                self.b.size[i] = fixed;
            }
        } else {
            let mut q = Seq::new(m.tb_stsz + 12, n, 4);
            for i in 0..n as usize {
                let Some(e) = q.next(rd, fsize) else { return MP4E_READ };
                self.b.size[i] = be32(&q.b[e..]);
            }
        }
        // 위치: stsc 묶음 × stco 덩어리
        let is64 = m.tb_co64 != 0;
        let cbase = if is64 { m.tb_co64 } else { m.tb_stco };
        if !rdb!(cbase + 4, 4) {
            return MP4E_READ;
        }
        let nchunk = be32(&h);
        if !rdb!(m.tb_stsc + 4, 4) {
            return MP4E_READ;
        }
        let nruns = be32(&h);
        if nchunk == 0 || nruns == 0 {
            return MP4E_READ;
        }
        let mut cq = Seq::new(cbase + 8, nchunk, if is64 { 8 } else { 4 });
        let mut rq = Seq::new(m.tb_stsc + 8, nruns, 12);
        let Some(r) = rq.next(rd, fsize) else { return MP4E_READ };
        let mut spc = be32(&rq.b[r + 4..]);
        let (mut nfirst, mut nspc, mut s) = (0xFFFF_FFFFu32, 0u32, 0u32);
        if rq.idx < rq.cnt {
            let Some(r2) = rq.next(rd, fsize) else { return MP4E_READ };
            nfirst = be32(&rq.b[r2..]);
            nspc = be32(&rq.b[r2 + 4..]);
        }
        let mut c = 1u32;
        while c <= nchunk && s < n {
            while c >= nfirst {
                // 다음 묶음으로
                spc = nspc;
                if rq.idx < rq.cnt {
                    let Some(r3) = rq.next(rd, fsize) else { return MP4E_READ };
                    nfirst = be32(&rq.b[r3..]);
                    nspc = be32(&rq.b[r3 + 4..]);
                } else {
                    nfirst = 0xFFFF_FFFF;
                }
            }
            let Some(e) = cq.next(rd, fsize) else { return MP4E_READ };
            let mut o = if is64 {
                if be32(&cq.b[e..]) != 0 { 0xFFFF_FFFF } else { be32(&cq.b[e + 4..]) }
            } else {
                be32(&cq.b[e..])
            };
            if o == 0xFFFF_FFFF {
                return self.pwhy(1); // 4GB 넘는 위치
            }
            let mut k = 0;
            while k < spc && s < n {
                self.b.off[s as usize] = o;
                o = o.wrapping_add(self.b.size[s as usize]);
                k += 1;
                s += 1;
            }
            c += 1;
        }
        if s < n {
            return MP4E_READ;
        }
        // 시각 (밀리초)
        if !rdb!(m.tb_stts + 4, 4) {
            return MP4E_READ;
        }
        let nstts = be32(&h);
        let mut tq = Seq::new(m.tb_stts + 8, nstts, 8);
        let mut t = 0u64;
        let mut i = 0u32;
        let mut k = 0;
        while k < nstts && i < n {
            let Some(e) = tq.next(rd, fsize) else { return MP4E_READ };
            let (cnt, d) = (be32(&tq.b[e..]), be32(&tq.b[e + 4..]));
            let mut j = 0;
            while j < cnt && i < n {
                self.b.dts[i as usize] = (t * 1000 / u64::from(m.timescale)) as u32;
                t += u64::from(d);
                j += 1;
                i += 1;
            }
            k += 1;
        }
        if i < n {
            let last0 = if i != 0 { self.b.dts[i as usize - 1] } else { 0 };
            let step = if i > 1 { self.b.dts[i as usize - 1].wrapping_sub(self.b.dts[i as usize - 2]) } else { 67 };
            let mut last = last0;
            while i < n {
                last = last.wrapping_add(step);
                self.b.dts[i as usize] = last;
                i += 1;
            }
        }
        self.dur_ms = (t * 1000 / u64::from(m.timescale)) as u32;
        // 키프레임
        let kn = (n as usize).div_ceil(8);
        self.b.key[..kn].fill(0);
        if m.tb_stss != 0 {
            if !rdb!(m.tb_stss + 4, 4) {
                return MP4E_READ;
            }
            let ns = be32(&h);
            let mut kq = Seq::new(m.tb_stss + 8, ns, 4);
            for _ in 0..ns {
                let Some(e) = kq.next(rd, fsize) else { return MP4E_READ };
                let v = be32(&kq.b[e..]);
                if v >= 1 && v <= n {
                    self.b.key[((v - 1) >> 3) as usize] |= 1u8 << ((v - 1) & 7);
                }
            }
        } else {
            self.b.key[..kn].fill(0xFF);
        }
        if self.b.key[0] & 1 == 0 {
            self.b.key[0] |= 1;
        }
        MP4E_NONE
    }

    /// MKV 열기: 머리를 다시 읽고 앞 샘플을 표에 넣음
    fn mkv_start(&mut self, rd: &mut dyn Mp4Read) -> u8 {
        let Some(h) = mkv::head(rd, self.fsize) else { return MP4E_READ };
        self.mkv_head = h;
        self.dur_ms = h.dur_ms;
        self.mkv_reset(h.first);
        self.mkv_fill(rd, 0);
        if self.n == 0 && !self.light_open {
            return MP4E_READ;
        }
        MP4E_NONE
    }

    /// 표를 비우고 `at`(Cluster)부터 다시
    fn mkv_reset(&mut self, at: u32) {
        self.mkv = Some(mkv::Walker::new(at, self.fsize, &self.mkv_head.video, self.mkv_head.scale));
        self.n = 0;
        self.mkv_raw = 0;
        self.cur = 0;
        self.mkv_eof = false;
        self.mkv_want = None;
    }

    /// 표에 다 들어왔고 더 걸어갈 것이 없는가 (MKV 가 아니면 늘 참)
    fn at_file_end(&self) -> bool {
        self.mkv.is_none() || (self.mkv_eof && self.n == self.mkv_raw)
    }

    /// MKV: `cur` 뒤로 32 샘플 넘게, `until_ms` 까지 표를 채움. 한 번에 2048 블록까지 (남으면 다음 부름에)
    fn mkv_fill(&mut self, rd: &mut dyn Mp4Read, until_ms: u32) {
        let cap = self.b.off.len().min(self.b.size.len()).min(self.b.dts.len()) as u32;
        let ahead = MKV_AHEAD.min(cap / 2);
        for _ in 0..2048 {
            // 뒤의 것을 충분히 본 샘플부터 해독 시각 확정: 남은 것 중 가장 이른 시각을 앞으로
            while self.n < self.mkv_raw && (self.mkv_raw - self.n >= ahead || self.mkv_eof) {
                let a = self.n as usize;
                let end = (self.n + ahead.max(1)).min(self.mkv_raw) as usize;
                let mut m = a;
                for j in a + 1..end {
                    if self.b.dts[j] < self.b.dts[m] {
                        m = j;
                    }
                }
                self.b.dts.swap(a, m);
                self.n += 1;
            }
            if self.mkv_eof || (self.n > self.cur + 32 && self.b.dts[self.n as usize - 1] >= until_ms) {
                return;
            }
            if self.mkv_raw >= cap {
                self.mkv_compact();
                if self.mkv_raw >= cap {
                    return;
                }
            }
            let Some(w) = self.mkv.as_mut() else { return };
            match w.next(rd) {
                mkv::Step::Frame(f) => {
                    let i = self.mkv_raw as usize;
                    if i == 0 && !f.key {
                        continue; // 키 프레임부터
                    }
                    self.b.off[i] = f.off;
                    self.b.size[i] = f.size;
                    self.b.dts[i] = f.ms;
                    let bit = 1u8 << (i & 7);
                    if f.key {
                        self.b.key[i >> 3] |= bit;
                    } else {
                        self.b.key[i >> 3] &= !bit;
                    }
                    self.mkv_raw += 1;
                }
                mkv::Step::End => self.mkv_eof = true,
                mkv::Step::Wait => return,
            }
        }
    }

    /// 표가 찼을 때: 지금 자리 앞의 마지막 키 프레임보다 앞은 버림
    fn mkv_compact(&mut self) {
        let mut k = self.cur.min(self.n);
        while k > 0 && !self.is_key(k) {
            k -= 1;
        }
        if k == 0 {
            k = self.cur.min(self.n);
        }
        if k == 0 {
            return;
        }
        let (s, r) = (k as usize, self.mkv_raw as usize);
        self.b.off.copy_within(s..r, 0);
        self.b.size.copy_within(s..r, 0);
        self.b.dts.copy_within(s..r, 0);
        for i in 0..r - s {
            let on = (self.b.key[(i + s) >> 3] >> ((i + s) & 7)) & 1;
            self.b.key[i >> 3] = self.b.key[i >> 3] & !(1 << (i & 7)) | on << (i & 7);
        }
        self.mkv_raw -= k;
        self.n -= k;
        self.cur -= k;
        self.pic_sample = self.pic_sample.saturating_sub(k);
        if self.lim != u32::MAX {
            self.lim = self.lim.saturating_sub(k);
        }
    }

    fn is_key(&self, i: u32) -> bool {
        (self.b.key[(i >> 3) as usize] >> (i & 7)) & 1 != 0
    }

    /// SPS·PPS 같은 NAL 하나를 시작 코드를 붙여 해독기에 (9.0.23 `feed_nal`): 돌려줌 = 그림 나옴 1 / 안 나옴 0 / 치명 오류 -1
    fn feed_nal(&mut self, nal: &[u8]) -> i32 {
        let mut tmp = [0u8; 4096 + 8];
        if nal.len() + 4 > tmp.len() {
            return -1;
        }
        tmp[3] = 1;
        tmp[4..4 + nal.len()].copy_from_slice(nal);
        if self.oh {
            let _ = self.dec.decode_nal(&tmp[..nal.len() + 4], 0);
            return 0;
        }
        let (mut left, mut p, mut pic, mut guard) = (nal.len() + 4, 0usize, 0, 8);
        while left > 0 && guard > 0 {
            guard -= 1;
            let (r, used) = self.dec.decode(&mut tmp[p..p + left]);
            match r {
                DecStatus::PicRdy => pic = 1,
                DecStatus::ParamSetError | DecStatus::MemAllocError => return -1,
                _ => {}
            }
            // 앞 그림을 마무리해 내놓고 0 을 돌려준 때(`PicRdy`)는 같은 NAL 을 한 번 더 주어야 한다 — 그만두면 다음 NAL 이 이 NAL 의 길이로 읽혀 멈췄음
            if used == 0 && r != DecStatus::HdrsRdy && r != DecStatus::PicRdy {
                break;
            }
            let used = used.min(left);
            p += used;
            left -= used;
        }
        pic
    }

    /// 해독 결과 그림을 잡아 둠 (9.0.23 `grab_pic`)
    fn grab_pic(&mut self) {
        if !self.dec.take_last_picture() {
            return;
        }
        let (wm, hm) = self.dec.mb_size();
        if wm == 0 || hm == 0 {
            return; // 그림이 나온 뒤 크기 정보가 바뀌어 사라짐 (깨진 파일)
        }
        self.mbw = wm * 16;
        self.mbh = hm * 16;
        match self.dec.cropping() {
            Some((l, w, t, h)) if w != 0 && h != 0 && l + w <= self.mbw && t + h <= self.mbh => {
                self.cl = l;
                self.cw = w;
                self.ct = t;
                self.ch = h;
            }
            _ => {
                self.cl = 0;
                self.ct = 0;
                self.cw = self.mbw;
                self.ch = self.mbh;
            }
        }
        self.have_pic = true;
        self.yuv_ok = true;
    }

    /// OpenH264 그림 → I420 복사 (9.0.23 `oh_take`): 해독기가 [`H264Dec::oh_take`] 로 복사하고 여기서는 크기·자르기만 잡는다
    fn oh_take(&mut self) {
        if let Some((mw, mh, w, h)) = self.dec.oh_take() {
            self.mbw = mw;
            self.mbh = mh;
            self.cl = 0;
            self.ct = 0;
            self.cw = w;
            self.ch = h;
            self.have_pic = true;
            self.yuv_ok = true;
        }
    }

    /// 해독기 안에 남은 그림을 버림 (9.0.23 `oh_drain`, 건너뛰기 때). 9.0.23 과 달리 참조 그림까지 비워 새로 시작 — 안 비우면 여러 번 건너뛴 뒤 그림이 멈춤
    fn oh_drain(&mut self) {
        while self.dec.flush_pic() {}
        self.dec.restart_oh();
    }

    /// 샘플 하나를 해독 (9.0.23 `decode_sample`): 1 = 그림 나옴, 0 = 안 나옴, -1 = 오류
    fn decode_sample(&mut self, rd: &mut dyn Mp4Read, i: u32) -> i32 {
        let sz = self.b.size[i as usize];
        if sz == 0 || sz > MAXSMP {
            return 0;
        }
        let off = self.b.off[i as usize];
        if !self.rdb(off, sz as usize) {
            return -1;
        }
        if !rd.read(off, &mut self.b.sbuf[..sz as usize]) {
            return if self.soft_read { SOFT_WAIT } else { -1 };
        }
        if self.mj {
            return self.avi_decode(i, sz);
        }
        if self.m4 {
            return self.m4v_decode(i, sz);
        }
        if self.oh && sz > self.len_size && mp4info::skip::can_skip(self.skip_nonref, self.b.sbuf[self.len_size as usize], self.later_in_window) {
            self.skipped += 1; // 참조 안 되는 프레임은 화면에 안 나오므로 해독 생략
            return 0;
        }
        let (mut p, mut pic) = (0u32, false);
        while p + self.len_size <= sz {
            let mut l = 0u32;
            for k in 0..self.len_size {
                l = l << 8 | u32::from(self.b.sbuf[(p + k) as usize]);
            }
            p += self.len_size;
            if l == 0 || l > sz - p {
                break;
            }
            // 큰 NAL 은 시작 코드와 함께 복사해 해독
            self.b.nal[..4].copy_from_slice(&[0, 0, 0, 1]);
            self.b.nal[4..4 + l as usize].copy_from_slice(&self.b.sbuf[p as usize..(p + l) as usize]);
            if self.oh {
                if self.dec.decode_nal(&self.b.nal[..l as usize + 4], i) > 0 {
                    self.oh_take();
                    let ts = self.dec.oh_ts();
                    self.pic_sample = ts;
                    pic = true;
                    let lg = if ts < i { self.b.dts[i as usize].wrapping_sub(self.b.dts[ts as usize]) } else { 0 };
                    if lg > self.lag_ms && lg < 1000 {
                        self.lag_ms = lg;
                    }
                }
                p += l;
                continue;
            }
            let (mut left, mut q, mut guard) = (l as usize + 4, 0usize, 8);
            while left > 0 && guard > 0 {
                guard -= 1;
                let (r, used) = self.dec.decode(&mut self.b.nal[q..q + left]);
                if r == DecStatus::PicRdy {
                    pic = true;
                } else if r == DecStatus::MemAllocError {
                    return -1;
                }
                if used == 0 && r != DecStatus::HdrsRdy && r != DecStatus::PicRdy {
                    break;
                }
                let used = used.min(left);
                q += used;
                left -= used;
            }
            p += l;
        }
        if pic && !self.oh {
            self.grab_pic();
            self.pic_sample = i;
        }
        i32::from(pic)
    }

    /// [`Player::open`] 과 같되 읽기를 덩어리째 `memo` 에 기억해, `rd` 가 한 번에 못 주고 `false` 를 돌려줘 열기가 실패해도 **같은 호출을 다시 하면 이미 받은 덩어리는 `rd` 를 안 부르고** 이어진다 (썸네일).
    /// 기억 자료는 샘플 읽기 칸(`sbuf`)을 열기 동안만 빌려 쓴다 — 그래서 이 열기는 끝의 "첫 키프레임 해독해 보기"를 하지 않는다(해독은 `frame` 몫이며, 이 크기·프로파일 거름은 그때 그림이 안 나오는 것으로 나타남). 칸이 [`MAXSMP`] 보다 작으면 기억 없이 그냥 연다. 열기가 끝나면(성공이든 실패든 호출 쪽이 정함) `memo.clear()` 해야 한다
    #[allow(clippy::too_many_arguments)]
    pub fn open_memo(&mut self, rd: &mut dyn Mp4Read, memo: &mut Memo, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        // 칸이 작으면 빌리지 않는다 (빌리면 `open` 이 빈 칸으로 해독하다 터짐)
        if self.b.sbuf.len() < MAXSMP as usize || self.b.nal.len() < MAXSMP as usize {
            return self.open(rd, fsize, scr, lines, fit, dither, maxfps);
        }
        let arena = core::mem::take(&mut self.b.sbuf);
        let arena2 = core::mem::take(&mut self.b.nal); // 가벼운 열기는 해독을 안 하므로 NAL 칸도 놀고 있음
        let mut m = MemoRd { inner: rd, arena: [&mut *arena, &mut *arena2], memo, fsize };
        self.light_open = true;
        let e = self.open(&mut m, fsize, scr, lines, fit, dither, maxfps);
        self.light_open = false;
        self.b.sbuf = arena;
        self.b.nal = arena2;
        e
    }

    /// 영상을 연다: `scr` 5·6·7·8·12, `lines` 192/212, `fit` 0 채움·1 비율 유지·2 늘림, `dither` 0~100, `maxfps` 0 = 원본 (9.0.23 `mp4p_open`). 성공 [`MP4E_NONE`]
    #[allow(clippy::too_many_arguments)]
    pub fn open(&mut self, rd: &mut dyn Mp4Read, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.close();
        self.fsize = fsize;
        if crate::mp4conv::pic_dims(scr, lines).is_none() {
            return MP4E_SCREEN;
        }
        let e = mp4info::probe(rd, fsize, &mut self.mi);
        if e != MP4E_NONE {
            return e;
        }
        if self.mi.avi != 0 {
            return self.avi_open(rd, scr, lines, fit, dither, maxfps);
        }
        if self.mi.vcodec != 0x6176_6331 && self.mi.vcodec != 0x6176_6333 {
            return MP4E_VCODEC;
        }
        if !mp4info::lim_size_ok(u32::from(self.mi.width), u32::from(self.mi.height)) {
            return self.pwhy(2);
        }
        if self.mi.tb_avcc == 0 || self.mi.tb_avcc_len < 8 {
            return self.pwhy(3);
        }
        let e = if self.mi.mkv != 0 { self.mkv_start(rd) } else { self.build_tables(rd) };
        if e != MP4E_NONE {
            self.reset_state();
            return e;
        }
        self.maxfps = maxfps.max(0) as u32;
        self.conv.open(scr, lines, fit, dither);
        self.pic_scr = scr;
        // avcC → SPS·PPS
        let mut av = [0u8; 1024];
        let al = (self.mi.tb_avcc_len as usize).min(av.len());
        if !self.rdb(self.mi.tb_avcc, al) || !rd.read(self.mi.tb_avcc, &mut av[..al]) || av[0] != 1 {
            self.reset_state();
            return self.pwhy(4);
        }
        self.len_size = u32::from(av[4] & 3) + 1;
        // Baseline 은 가벼운 h264bsd, Main/High 는 OpenH264 (해독기가 `open_oh` 를 안 만들었으면 못 엶 = 이유 5)
        let oh = av[1] != 66;
        if oh {
            if !self.dec.open_oh() {
                self.reset_state();
                return self.pwhy(5);
            }
            self.oh = true;
        } else if !self.dec.init() {
            self.reset_state();
            return self.pwhy(6);
        }
        let mut pos = 6usize;
        let nsps = usize::from(av[5] & 31);
        let mut ok = true;
        for _ in 0..nsps {
            if !ok {
                break;
            }
            if pos + 2 > al {
                ok = false;
                break;
            }
            let l = usize::from(av[pos]) << 8 | usize::from(av[pos + 1]);
            pos += 2;
            if pos + l > al {
                ok = false;
                break;
            }
            if self.feed_nal(&av[pos..pos + l]) < 0 {
                ok = false;
            }
            pos += l;
        }
        if ok && pos < al {
            let npps = usize::from(av[pos]);
            pos += 1;
            for _ in 0..npps {
                if !ok {
                    break;
                }
                if pos + 2 > al {
                    ok = false;
                    break;
                }
                let l = usize::from(av[pos]) << 8 | usize::from(av[pos + 1]);
                pos += 2;
                if pos + l > al {
                    ok = false;
                    break;
                }
                if self.feed_nal(&av[pos..pos + l]) < 0 {
                    ok = false;
                }
                pos += l;
            }
        }
        if !ok {
            self.close();
            return self.pwhy(7);
        }
        self.open = true;
        self.cur = 0;
        if self.light_open {
            self.have_pic = false;
            self.lag_ms = 0;
            self.dropped = 0;
            self.skipped = 0;
            self.later_in_window = false;
            self.shown_ms = 0;
            self.ended = false;
            return MP4E_NONE;
        }
        // 첫 키프레임을 해독해 보아 이 프로파일(CABAC 등)을 거른다
        let r = self.decode_sample(rd, 0);
        if self.oh {
            // 순서 바꾸기 때문에 첫 그림이 늦게 나올 수 있음: 몇 샘플 더 해독해 크기를 알아낸 뒤 처음으로 되돌림
            let mut k = 1;
            while k < self.n && k < 16 && !self.have_pic {
                self.decode_sample(rd, k);
                k += 1;
            }
            if !self.have_pic && self.dec.flush_pic() {
                self.oh_take();
            }
            if !self.have_pic {
                self.close();
                return self.pwhy(8);
            }
            while self.dec.flush_pic() {} // 처음부터 틀 때는 9.0.23 처럼 해독해 본 첫 그림을 남겨 바로 보임
            self.lag_ms = 0;
        } else if r <= 0 || !self.have_pic {
            self.close();
            return self.pwhy(9);
        }
        if !mp4info::lim_size_ok(self.cw, self.ch) {
            self.close();
            return self.pwhy(10);
        }
        self.cur = if self.oh { 0 } else { 1 };
        if self.oh {
            self.have_pic = false;
        }
        self.mi.width = self.cw as u16;
        self.mi.height = self.ch as u16;
        self.dropped = 0;
        self.skipped = 0;
        self.later_in_window = false;
        self.shown_ms = 0;
        self.ended = false;
        MP4E_NONE
    }

    /// AVI 한 조각 = JPEG 한 장 (9.0.23 `avi_decode`, 조각은 `sbuf` 에 읽어 둠): 1 = 그림 나옴, 0 = 깨진 장은 건너뜀
    fn avi_decode(&mut self, _i: u32, sz: u32) -> i32 {
        let Ok((w, h)) = crate::jpegdec::decode(self.b.jpg, &self.b.sbuf[..sz as usize], self.b.nal, crate::jpegdec::OUT_BYTES as u32) else {
            return 0;
        };
        self.mbw = (w as u32 + 1) & !1;
        self.mbh = (h as u32 + 1) & !1;
        self.cl = 0;
        self.ct = 0;
        self.cw = w as u32;
        self.ch = h as u32;
        self.have_pic = true;
        self.yuv_ok = true;
        1
    }

    /// AVI 한 조각 = MPEG-4 그림 (한 조각에 둘일 수도, 다음 조각에서 나올 수도 있음): 1 = 그림 나옴
    fn m4v_decode(&mut self, i: u32, sz: u32) -> i32 {
        let d = &self.b.sbuf[..sz as usize];
        if self.skip_nonref && self.later_in_window && crate::mpeg4::Mpeg4::only_b(d) {
            self.skipped += 1; // 아무도 기대지 않고 화면에도 안 나올 그림
            return 0;
        }
        let pic = self.dec.decode_m4v(d);
        // B 그림이 있는 파일은 한 장 늦게 나오므로 그만큼 미리 해독
        let lags = self.dec.m4v_lags();
        self.lag_ms = if lags { (100_000 / self.mi.fps100.max(1)).min(999) } else { 0 };
        if pic {
            self.oh_take();
            self.pic_sample = i.saturating_sub(u32::from(lags));
        }
        i32::from(pic)
    }

    /// AVI(MJPEG·MPEG-4)를 연다 (9.0.23 `avi_open`): 머리·색인을 읽어 조각 표를 만들고 첫 장을 해독해 본다
    fn avi_open(&mut self, rd: &mut dyn Mp4Read, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        use crate::jpegdec::{MAXH, MAXW, OUT_BYTES, PLANES_BYTES};
        let m4 = self.mi.vcodec == 0x5856_4944;
        if m4 {
            if !mp4info::lim_size_ok(u32::from(self.mi.width), u32::from(self.mi.height)) {
                return self.pwhy(2);
            }
        } else if usize::from(self.mi.width) > MAXW || usize::from(self.mi.height) > MAXH {
            return MP4E_PROFILE;
        }
        // 썸네일로 열 때(`light_open`)는 `nal` 을 읽기 기억에 빌려 줘 비어 있다 — 해독할 때는 돌아와 있음
        if !m4 && ((!self.light_open && self.b.nal.len() < OUT_BYTES) || self.b.jpg.len() < PLANES_BYTES) {
            return MP4E_PROFILE; // (9.0.23: 그림 자리를 못 잡음)
        }
        let cap = self.b.off.len();
        self.b.key[..cap / 8].fill(0);
        let mut ai = crate::avi::AviInfo::default();
        let tabs = crate::avi::AviTabs { voff: &mut *self.b.off, vsize: &mut *self.b.size, vkey: &mut *self.b.key, aoff: &mut [], asize: &mut [] };
        let e = crate::avi::parse(rd, self.fsize, &mut ai, Some(tabs));
        if e != MP4E_NONE {
            self.reset_state();
            return e;
        }
        self.n = ai.nv;
        if !m4 {
            self.b.key[..(self.n as usize).div_ceil(8)].fill(0xFF); // MJPEG 는 모든 장이 키
        }
        for i in 0..self.n as usize {
            self.b.dts[i] = (i as u64 * 1000 * u64::from(ai.scale) / u64::from(ai.rate)) as u32;
        }
        self.dur_ms = (u64::from(self.n) * 1000 * u64::from(ai.scale) / u64::from(ai.rate)) as u32;
        self.maxfps = maxfps.max(0) as u32;
        self.conv.open(scr, lines, fit, dither);
        self.pic_scr = scr;
        if m4 {
            const UP: u32 = 0xDFDF_DFDF;
            if !self.dec.open_m4v(ai.vfcc & UP == u32::from_le_bytes(*b"XVID") & UP) {
                self.reset_state();
                return self.pwhy(5);
            }
            (self.m4, self.oh) = (true, true);
            // 해독기 머리가 파일 머리에 따로 있는 파일
            let (off, len) = ai.vex;
            let mut x = [0u8; 512];
            let len = (len as usize).min(x.len());
            if len > 4 && self.rdb(off, len) && rd.read(off, &mut x[..len]) {
                self.dec.decode_m4v(&x[..len]);
            }
        } else {
            self.mj = true;
        }
        self.open = true;
        self.cur = 0;
        if self.light_open {
            self.have_pic = false;
            self.dropped = 0;
            self.shown_ms = 0;
            self.ended = false;
            return MP4E_NONE;
        }
        let mut r = self.decode_sample(rd, 0);
        let mut k = 1;
        while r <= 0 && k < self.n && k < 8 {
            r = self.decode_sample(rd, k);
            k += 1;
        }
        if r <= 0 || !self.have_pic {
            self.close();
            return MP4E_PROFILE;
        }
        if m4 {
            // 크기를 알았으니 처음부터 다시
            self.oh_drain();
            self.have_pic = false;
            self.cur = 0;
        } else {
            self.cur = 1;
        }
        self.dropped = 0;
        self.shown_ms = 0;
        self.ended = false;
        self.mi.width = self.cw as u16;
        self.mi.height = self.ch as u16;
        MP4E_NONE
    }

    fn reset_state(&mut self) {
        if self.oh {
            self.dec.close_oh();
        }
        self.oh = false;
        self.m4 = false;
        self.lag_ms = 0;
        self.later_in_window = false;
        self.skipped = 0;
        self.mj = false;
        self.yuv_ok = false;
        self.enh_ok = false;
        self.open = false;
        self.n = 0;
        self.cur = 0;
        self.have_pic = false;
        self.mkv = None;
    }

    /// 닫기 (9.0.23 `mp4p_close`)
    pub fn close(&mut self) {
        self.reset_state();
        self.dur_ms = 0;
        self.dropped = 0;
        self.ended = false;
        self.shown_ms = 0;
    }

    /// 최대 fps 제한이 넘기기 전 시각을 기다리지 않게 (뒤로 넘기면 그 시각이 될 때까지 그림이 섰음 — 9.0.23 도 같았음). 넘긴 뒤 부른다
    pub fn fps_restart(&mut self) {
        self.shown_ms = 0;
    }

    /// `t_ms` 이하의 가장 가까운 키프레임으로 옮긴다. 그 시각(ms)을 돌려줌 (9.0.23 `mp4p_seek`)
    pub fn seek(&mut self, rd: &mut dyn Mp4Read, t_ms: u32) -> u32 {
        if !self.open {
            return 0;
        }
        if self.mkv.is_some() {
            // 표에 있는 범위 밖이면 그 근처 Cluster 부터 다시 채움
            let inside = self.n != 0 && t_ms >= self.b.dts[0] && (t_ms < self.b.dts[self.n as usize - 1] || self.at_file_end());
            if !inside {
                let Some(at) = mkv::seek(rd, self.fsize, &self.mkv_head, t_ms) else {
                    self.mkv_reset(self.mkv_head.first);
                    self.mkv_want = Some(t_ms);
                    self.have_pic = false;
                    self.ended = false;
                    if self.oh {
                        self.oh_drain();
                    }
                    return t_ms;
                };
                self.mkv_reset(at);
                for _ in 0..64 {
                    self.cur = self.n.saturating_sub(1);
                    self.mkv_fill(rd, t_ms);
                    if self.mkv_eof || (self.n != 0 && self.b.dts[self.n as usize - 1] > t_ms) {
                        break;
                    }
                }
                self.cur = 0;
            }
            // 아직 거기까지 못 걸었으면(읽기가 덜 옴) 시각만 돌려주고 `frame` 이 이어서 채움
            if self.n == 0 || (!self.at_file_end() && self.b.dts[self.n as usize - 1] < t_ms) {
                self.cur = 0;
                self.have_pic = false;
                self.ended = false;
                if self.oh {
                    self.oh_drain();
                }
                return t_ms;
            }
        }
        let mut i = 0;
        let mut k = 0;
        while k < self.n && self.b.dts[k as usize] <= t_ms {
            if self.is_key(k) {
                i = k;
            }
            k += 1;
        }
        self.cur = i;
        self.have_pic = false;
        self.ended = false;
        if self.oh {
            self.oh_drain();
        }
        self.b.dts[i as usize]
    }

    /// 재생 중 `now_ms` 에서 뒤쪽 `t_ms` 로 넘기기: 반드시 `now_ms` 보다 뒤의 키프레임으로 간다. 그 시각을 돌려줌, 뒤에 키프레임이 더 없으면 그대로 두고 `now_ms`.
    /// ([`Player::seek`] 는 `t_ms` 이하의 키프레임이라, 키프레임 사이가 넘기는 폭보다 길면 제자리나 앞으로 돌아왔음)
    pub fn seek_ahead(&mut self, rd: &mut dyn Mp4Read, now_ms: u32, t_ms: u32) -> u32 {
        if !self.open || t_ms <= now_ms {
            return self.seek(rd, t_ms);
        }
        if self.mkv.is_none() {
            // 표에 파일 전체가 있음: `t_ms` 이하의 마지막 키프레임, 그것이 지금보다 앞이면 지금 다음의 첫 키프레임
            let mut to = None;
            for k in (0..self.n).filter(|&k| self.is_key(k)) {
                let d = self.b.dts[k as usize];
                if d > now_ms && (d <= t_ms || to.is_none()) {
                    to = Some(d);
                }
                if d > t_ms {
                    break;
                }
            }
            return match to {
                Some(d) => self.seek(rd, d),
                None => now_ms,
            };
        }
        // MKV 는 표에 근처만 있음: 뒤의 키프레임이 표에 보이면 거기로, 아니면 조금씩 더 멀리
        let mut t = t_ms;
        for _ in 0..MKV_AHEAD_TRIES {
            let at = self.seek(rd, t);
            if at > now_ms {
                return at; // 읽기가 덜 와 시각만 돌려준 때도 여기 (`frame` 이 이어서 찾음)
            }
            let next = (0..self.n).find(|&k| self.is_key(k) && self.b.dts[k as usize] > now_ms).map(|k| self.b.dts[k as usize]);
            t = match next {
                Some(d) => d,
                None if self.at_file_end() || t >= self.len_ms() => break,
                None => t.saturating_add(5000),
            };
        }
        self.seek(rd, now_ms);
        now_ms
    }

    /// `t_ms` 에 보여야 할 그림까지 해독해 화면용으로 바꾼다. 1 = 새 그림 만들어짐, 0 = 아직, -1 = 끝에 이르러 더 없음 (9.0.23 `mp4p_frame`, `budget_ms` 시계는 없음)
    pub fn frame(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32) -> i32 {
        self.frame_par(rd, t_ms, budget_ms, None)
    }

    fn catch_up(&mut self, t_ms: u32) {
        // 너무 뒤처지면(1초 넘게) 가장 가까운 키프레임으로 건너뜀
        if self.cur < self.n && t_ms > self.b.dts[self.cur as usize].wrapping_add(1000) {
            let mut k = self.cur;
            let mut j = self.cur;
            while j < self.n && self.b.dts[j as usize] <= t_ms {
                if self.is_key(j) {
                    k = j;
                }
                j += 1;
            }
            if k > self.cur {
                self.dropped += k - self.cur;
                self.cur = k;
                if self.oh {
                    self.oh_drain();
                }
            }
        }
    }

    /// [`Player::frame`] 을 일꾼에 맡기기 앞서 이 코어가 할 일: `frame(t_ms)` 가 읽을 샘플의 (위치, 길이)를 `out` 에 담고 (개수, 샘플 끝 번호)를 돌려줌.
    /// 합이 `room` 바이트를 넘지 않게. `index` 에는 샘플 번호. MKV 는 여기서 표를 채운다 (일꾼은 파일을 못 읽음)
    pub fn upcoming(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, out: &mut [(u32, u32)], index: &mut [u32], room: usize) -> (usize, u32) {
        if !self.open {
            return (0, 0);
        }
        if self.mkv.is_some() {
            if let Some(want) = self.mkv_want {
                let Some(at) = mkv::seek(rd, self.fsize, &self.mkv_head, want) else { return (0, 0) };
                self.mkv_reset(at);
            }
            self.mkv_fill(rd, t_ms.saturating_add(2000));
        }
        self.catch_up(t_ms);
        let (mut k, mut used, mut i) = (0usize, 0usize, self.cur);
        while k < out.len() && i < self.n && self.b.dts[i as usize] <= t_ms.wrapping_add(self.lag_ms) {
            let (off, sz) = (self.b.off[i as usize], self.b.size[i as usize]);
            if sz != 0 && sz <= MAXSMP {
                if used + sz as usize > room {
                    break;
                }
                used += sz as usize;
                out[k] = (off, sz);
                index[k] = i;
                k += 1;
            }
            i += 1;
        }
        (k, i)
    }

    /// 다음 `frame` 이 해독할 끝 샘플 번호 (`u32::MAX` = 제한 없음)
    pub fn set_limit(&mut self, end: u32) {
        self.lim = end;
    }

    /// 샘플이 없어도 `frame` 을 불러야 하는가: 아직 안 바꾼 그림이 있거나, 끝까지 해독하고 끝 처리(남은 그림·끝 표시)를 안 함
    pub fn needs_frame(&self) -> bool {
        self.open && (self.have_pic || (!self.ended && self.cur >= self.n && self.at_file_end()))
    }

    /// 파일을 못 읽음 = 끝 (이 코어가 대신 읽다가 실패했을 때)
    pub fn fail_end(&mut self) {
        self.cur = self.n;
        self.mkv = None;
        self.ended = true;
    }

    /// [`Player::frame`] 의 화면 변환(줄이기)을 일꾼과 함께 (`duo` 가 `None` 이면 혼자 — 결과는 같음)
    pub fn frame_par(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32, duo: Option<&dyn Duo>) -> i32 {
        if !self.open {
            return -1;
        }
        let t0 = rd.now_ms().unwrap_or(0);
        let mut decoded = false;
        if self.mkv.is_some() {
            if let Some(want) = self.mkv_want {
                let Some(at) = mkv::seek(rd, self.fsize, &self.mkv_head, want) else { return 0 };
                self.mkv_reset(at);
            }
            self.mkv_fill(rd, t_ms.saturating_add(2000));
        }
        self.catch_up(t_ms);
        // 순서 바꾸기로 늦게 나오는 만큼(`lag_ms`) 미리 해독
        while self.cur < self.n.min(self.lim) && self.b.dts[self.cur as usize] <= t_ms.wrapping_add(self.lag_ms) {
            // 이 샘플이 이번 호출의 마지막이 아니면 건너뛸 수 있음
            self.later_in_window = self.cur + 1 < self.n && self.b.dts[self.cur as usize + 1] <= t_ms.wrapping_add(self.lag_ms);
            let r = self.decode_sample(rd, self.cur);
            if r == SOFT_WAIT {
                return 0; // 썸네일: 이 샘플의 읽기가 아직 — `cur`·이미 나온 그림(`have_pic`)을 그대로 두고 바로 돌아가 다음 부름에 이어서 (그래야 바로 읽을 때와 같은 그림이 나옴)
            }
            self.cur += 1;
            if r < 0 {
                self.ended = true;
                break;
            }
            if r > 0 {
                decoded = true;
            }
            if budget_ms != 0
                && let Some(now) = rd.now_ms()
                && now.wrapping_sub(t0) >= budget_ms
            {
                break; // 시간 제한: 나머지 해독은 다음 프레임에
            }
        }
        let at_end = self.cur >= self.n && self.at_file_end();
        if at_end && self.oh {
            // 끝: 해독기에 남은 그림
            while self.dec.flush_pic() {
                self.oh_take();
            }
            decoded = true;
        }
        if at_end {
            self.ended = true;
        }
        if self.have_pic && self.maxfps != 0 && self.shown_ms != 0 && t_ms < self.shown_ms + 1000 / self.maxfps {
            return 0; // 최대 fps 제한: 해독은 하되 화면 변환은 미룸
        }
        if self.have_pic && self.raw {
            // V9990 으로 내보낼 때는 변환 없이 (`rgb32` 가 해독 그림에서 직접)
            self.enhance_now();
            self.have_pic = false;
            self.shown_ms = t_ms;
            return 1;
        }
        if self.have_pic {
            self.enhance_now();
            let yuv: &[u8] = if self.mj { &*self.b.nal } else { self.dec.picture() };
            let yuv: &[u8] = match &self.enh {
                Some(e) if self.enh_ok => e,
                _ => yuv,
            };
            let pic = Pic { yuv, mbw: self.mbw, mbh: self.mbh, cw: self.cw, ch: self.ch, cl: self.cl, ct: self.ct };
            if self.fast {
                self.conv.convert_fast(&pic);
            } else {
                self.conv.convert_par(&pic, duo);
            }
            self.have_pic = false;
            self.shown_ms = t_ms;
            return 1;
        }
        if self.ended && at_end && !decoded { -1 } else { 0 }
    }
}


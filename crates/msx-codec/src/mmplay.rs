// made in Kim.T.W. 수정일 : 2026-12-30
//! MP4 재생 엔진 — `mmvid` 가 9.0.23 의 `mp4p_*` 함수들(`mp4play.c`)을 부르던 자리. 영상 해독기(`Player`)와 소리(`Audio`)를 한 상자로 묶어 `Mp4Engine` 으로 빌려 준다.
//! 파일은 호출마다 `Mp4Read` 로 받는다(USB 호스트가 틱마다 따로 오기 때문).

use crate::mp4audio::{AacDec, Audio};
use crate::mp4conv::Duo;
use crate::mp4info::{Mp4Info, Mp4Read};
pub use crate::mp4play::Memo;
use crate::mp4play::{H264Dec, MEMO_CHUNK, MEMO_SLOTS, MemoRd, Player};
use msx_types::Rgb32;
use core::sync::atomic::{AtomicU8, Ordering};

/// 일꾼에 맡겨 두는 일 (`msx_core::msx::Fork::spawn`). 일꾼 코어에서 [`Job::run`] 이 한 번 돈다
pub trait Job: Send {
    fn run(&mut self);
}

/// [`VideoJob`] 의 상태: 쉼 → 맡김 → 하는 중 → 다 됨 → (거둠) 쉼
const IDLE: u8 = 0;
const QUEUED: u8 = 1;
const RUNNING: u8 = 2;
const DONE: u8 = 3;
/// 한 번 맡길 때 해독하는 샘플 수 상한 (뒤처졌을 때 따라잡는 몫)
const BATCH: usize = 4;
/// 읽어 둔 샘플 자리의 권장 크기
pub const STAGE_BYTES: usize = 4 << 20;
/// 열 때의 읽기 기억 자리 크기
pub const OPEN_BYTES: usize = MEMO_CHUNK * MEMO_SLOTS;
/// 영상 시계보다 이만큼 앞서 해독해 둠 (ms) — 일꾼이 하는 동안 흐르는 시간 몫
const LEAD_MS: u32 = 30;
/// V9990 영상 그림의 줄 수
pub const V9_LINES: u32 = 240;
/// V9990 에 쓸 그림(`0x00RRGGBB`)에서 "영상 점" 표시 — 표시줄·이름표를 그리면 지워짐. 색 바꾸기는 이 비트를 안 봄
pub const V9_VIDEO: u32 = 0x0100_0000;

/// 읽어 둔 샘플만 주는 읽기 (일꾼은 USB 를 못 읽음)
struct Staged<'a> {
    items: &'a [(u32, u32)],
    data: &'a [u8],
}

impl Mp4Read for Staged<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        let mut at = 0usize;
        for &(o, n) in self.items {
            if o == off && buf.len() == n as usize {
                buf.copy_from_slice(&self.data[at..at + n as usize]);
                return true;
            }
            at += n as usize;
        }
        false
    }
}

/// 영상 해독을 일꾼 코어에서: 메인이 샘플을 읽어 [`VideoJob`] 에 담아 맡기고, 끝난 것을 거둔다.
/// **상태가 `QUEUED`·`RUNNING` 인 동안 메인은 이 값을 만지지 않는다** (상태는 밖에 따로 있음)
pub struct VideoJob<'a, D: H264Dec> {
    p: Player<'a, D>,
    stage: &'a mut [u8],
    state: &'a AtomicU8,
    items: [(u32, u32); BATCH],
    n: usize,
    t: u32,
    r: i32,
    /// 겹쳐 그릴 큰 그림(원래 화질)을 만드는 자리, 만들 크기(0 = 안 만듦)와 화면 전체용인지, 지금 들어 있는 것
    hi: Option<&'a mut [u32]>,
    hi_want: (u32, u32, bool),
    hi_have: (u32, u32, bool),
    /// V9990 그림용이면 그 가로 점 수 (0 = MSX 그림)
    v9: u32,
    /// `hi` 의 그림을 메인이 이미 가져감 (자리를 맞바꿈)
    hi_taken: bool,
}

impl<'a, D: H264Dec> VideoJob<'a, D> {
    /// `stage` = 읽어 둘 자리 ([`STAGE_BYTES`]), `state` = 0 인 상태 칸
    pub fn new(p: Player<'a, D>, stage: &'a mut [u8], state: &'a AtomicU8) -> Self {
        Self { p, stage, state, items: [(0, 0); BATCH], n: 0, t: 0, r: 0, hi: None, hi_want: (0, 0, false), hi_have: (0, 0, false), v9: 0, hi_taken: false }
    }

    /// 겹쳐 그리기용 자리 ([`crate::hipic::HI_PIXELS`] 점)
    pub fn set_hi_buf(&mut self, buf: &'a mut [u32]) {
        self.hi = Some(buf);
    }

    /// 화질 보정에 쓸 자리
    pub fn set_enhance_buf(&mut self, buf: &'a mut [u8]) {
        self.p.set_enhance_buf(buf);
    }
}

impl<D: H264Dec + Send> Job for VideoJob<'_, D> {
    fn run(&mut self) {
        if self.state.compare_exchange(QUEUED, RUNNING, Ordering::AcqRel, Ordering::Relaxed).is_err() {
            return; // 그 사이 거둠
        }
        let mut rd = Staged { items: &self.items[..self.n], data: self.stage };
        self.r = self.p.frame(&mut rd, self.t, 0);
        self.p.set_limit(u32::MAX);
        let (w, h, full) = self.hi_want;
        if w == 0 {
            self.hi_have = (0, 0, false);
        } else if self.r == 1 || (self.r == 0 && self.hi_have != self.hi_want) {
            let ok = self.hi.as_deref_mut().is_some_and(|d| {
                if self.v9 != 0 && !full { self.p.hi_v9(d, (w as usize, h as usize), (self.v9, V9_LINES)) } else { self.p.hi_pic(d, w as usize, h as usize, full) }
            });
            self.hi_have = if ok { self.hi_want } else { (0, 0, false) };
            self.hi_taken = false;
        }
        self.state.store(DONE, Ordering::Release);
    }
}

/// [`Mp4Play`] 의 영상 재생기: 직접 가지거나(일꾼 없이), 일꾼 일 안에 있거나
#[allow(clippy::large_enum_variant)] // 할당이 없는 판(no_std)이라 상자에 못 담음. 엔진은 하나뿐
enum Video<'a, D: H264Dec> {
    Own(Player<'a, D>),
    Bg(&'a mut VideoJob<'a, D>, &'a AtomicU8),
}

/// 마지막으로 만든 그림의 모양과 팔레트 (9.0.23 `Mp4Pic`)
#[derive(Clone, Copy, Debug)]
pub struct PicInfo {
    pub scr: i32,
    pub w: i32,
    pub h: i32,
    pub stride: i32,
    pub npal: i32,
    pub pal: [[u8; 3]; 16],
}

impl PicInfo {
    /// 그림 바이트 수 (줄 바이트 × 줄 수)
    pub fn bytes(&self) -> usize {
        (self.stride * self.h) as usize
    }
}

/// 화면에 겹쳐 그릴 원래 화질 그림과, MSX 화면에 써 넣은 그림(같은 점에만 겹침)
#[derive(Debug)]
pub struct Overlay<'x> {
    /// 점 `0x00RRGGBB`, `w`×`h` — MSX 그림의 위 `lines` 줄 · 가로 전체 자리
    pub pix: &'x [u32],
    pub w: u32,
    pub h: u32,
    /// VRAM 에 써 넣은 바이트 (`stride`×`lines`), 화면 번호(5~8·12). V9990(13·14)은 점마다 한 비트(높은 비트가 왼쪽, 1 = 영상 점)
    pub key: &'x [u8],
    pub scr: i32,
    pub stride: u32,
    pub lines: u32,
    /// 새 그림마다 늘어남
    pub seq: u32,
    /// `pix` 가 MSX 그림 자리가 아니라 노트북 화면 전체용 ([`Mp4Engine::set_full`])
    pub full: bool,
}

/// 메인이 쥐는 겹쳐 그리기 자리: 일꾼의 큰 그림을 옮겨 두는 곳과 그때의 MSX 그림
struct Front<'a> {
    pix: &'a mut [u32],
    key: &'a mut [u8],
    /// (w, h, scr, stride, lines, 화면 전체용) — `None` = 겹칠 것 없음
    meta: Option<(u32, u32, i32, u32, u32, bool)>,
    seq: u32,
}

/// `mmvid` 가 쓰는 MP4 재생 기능
pub trait Mp4Engine: core::fmt::Debug {
    /// 열기 (9.0.23 `mp4p_open`): 오류 코드(0 = 성공)
    #[allow(clippy::too_many_arguments)]
    fn open(&mut self, rd: &mut dyn Mp4Read, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8;
    /// 열기를 거절한 이유 (`mp4p_why`)
    fn why(&self) -> i32;
    fn close(&mut self);
    fn len_ms(&self) -> u32;
    fn seek(&mut self, rd: &mut dyn Mp4Read, t_ms: u32) -> u32;
    /// `now_ms` 를 보던 중 뒤쪽 `t_ms` 로 넘기기: 지금보다 뒤의 키프레임으로 (더 없으면 그대로 `now_ms`)
    fn seek_ahead(&mut self, rd: &mut dyn Mp4Read, now_ms: u32, t_ms: u32) -> u32 {
        let _ = now_ms;
        self.seek(rd, t_ms)
    }
    /// 넘긴 바로 뒤: 최대 fps 제한의 기준 시각을 새로 ([`Player::fps_restart`](crate::mp4play::Player::fps_restart))
    fn fps_restart(&mut self) {}
    /// 1 = 새 그림, 0 = 아직, -1 = 끝
    /// `budget_ms` = 한 번에 해독에 쓸 시간 한도(0 = 없음, `rd` 에 시계가 있을 때만)
    fn frame(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32) -> i32;
    /// [`Mp4Engine::frame`] 의 화면 변환을 일꾼과 함께 (기본: 혼자). 결과는 같다
    fn frame_par(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32, _duo: Option<&dyn Duo>) -> i32 {
        self.frame(rd, t_ms, budget_ms)
    }
    fn ended(&self) -> bool;
    /// 지금 그림의 모양(열려 있지 않으면 `None`)
    fn pic(&self) -> Option<PicInfo>;
    /// 완성 그림
    fn image(&self) -> &[u8];
    /// 빠른 화면 처리(`Mp4Fast=1`)를 켜고 끔 (9.0.23 `mp4p_fast`)
    fn set_fast(&mut self, fast: bool);
    /// 참조 안 되는 프레임의 해독 건너뛰기(`Mp4SkipNonRef=1`, Main/High 만)를 켜고 끔 (9.0.23 `mp4p_skip_nonref`)
    fn set_skip_nonref(&mut self, _on: bool) {}
    /// V9990 출력 중이면 `true`: `frame` 이 화면 변환을 건너뛴다 (9.0.23 `mp4p_raw`)
    fn set_raw(&mut self, raw: bool);
    /// 마지막 해독 그림을 V9990 용 32비트 RGB 로 (9.0.23 `mp4p_rgb32`). 그림이 아직 없으면 `false`
    fn rgb32(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32) -> bool;
    /// [`Mp4Engine::rgb32`] 를 줄 띠로 갈라 일꾼과 함께 (기본: 혼자). 결과는 같다
    #[allow(clippy::too_many_arguments)]
    fn rgb32_par(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32, _duo: Option<&dyn Duo>) -> bool {
        self.rgb32(dst, dw, dh, stride, quick, fill)
    }
    /// 재생하려고 연 영상의 화면 번호 (썸네일용 열기·닫힘은 `None`)
    fn video_scr(&self) -> Option<i32> {
        None
    }
    /// [`Mp4Engine::open`] 과 같되 읽기를 `memo` 에 덩어리째 기억해, `rd` 가 `false`(아직 안 옴)를 돌려줘 실패한 열기를 같은 호출로 다시 해도 받은 덩어리는 다시 안 읽음 (썸네일). 기본: 기억 없이 `open`.
    /// 열린 뒤·포기할 때 부른 쪽이 `memo.clear()` 해야 한다
    #[allow(clippy::too_many_arguments)]
    fn open_memo(&mut self, rd: &mut dyn Mp4Read, _memo: &mut Memo, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.open(rd, fsize, scr, lines, fit, dither, maxfps)
    }
    /// 썸네일: `true` 면 `frame` 이 샘플 읽기 실패(아직 안 옴)에서 그 샘플을 버리지 않고 멈춰, 같은 호출을 다시 하면 이어서 읽음. 끝나면 `false` 로 되돌려야 한다 (닫아도 안 지워짐)
    fn set_soft_read(&mut self, _on: bool) {}
    /// 마지막 해독 그림의 밝기(Y)만 `w`×`h` 점(점마다 1바이트)으로 줄여 `dst` 에 씀 — 영상 썸네일(X86MM 31h). 돌려줌 = 그림 영역의 줄 범위, 그림이 없거나 지원 안 하면 `None`
    fn luma_thumb(&self, _dst: &mut [u8], _w: u32, _h: u32, _letterbox: bool) -> Option<(u32, u32)> {
        None
    }
    /// [`Mp4Engine::luma_thumb`] 의 색 판: 점마다 평균 RGB 3바이트. 돌려줌 = 그림이 놓인 네모 (왼쪽, 위, 오른쪽 다음, 아래 다음)
    fn rgb_thumb(&self, _dst: &mut [u8], _w: u32, _h: u32, _letterbox: bool) -> Option<(u32, u32, u32, u32)> {
        None
    }
    // ---- 일꾼 해독 (기본: 없음) ----
    /// 일꾼에 맡겨 해독할 수 있게 만든 엔진인가
    fn bg_ready(&self) -> bool {
        false
    }
    /// 일꾼이 지금 해독 중(이거나 맡겨 둔 상태)
    fn bg_busy(&self) -> bool {
        false
    }
    /// 일꾼이 다 한 결과를 거둠 (`frame` 의 돌려주는 값). 없으면 `None`
    fn bg_collect(&mut self) -> Option<i32> {
        None
    }
    /// `t_ms` 에 쓸 샘플을 읽어 두고 맡길 일을 돌려줌 (할 것이 없으면 `None`). 못 맡기면 [`Mp4Engine::bg_unpost`]
    fn bg_post(&mut self, _rd: &mut dyn Mp4Read, _t_ms: u32) -> Option<&mut dyn Job> {
        None
    }
    fn bg_unpost(&mut self) {}
    // ---- 화질 (일꾼 해독일 때만) ----
    /// 겹쳐 그릴 큰 그림의 크기: MSX 그림 칸 `w`×`h` 점이 `disp_lines` 줄일 때 (`w` 0 = 끔)
    fn set_overlay(&mut self, _w: u32, _h: u32, _disp_lines: u32) {}
    /// 겹칠 그림을 화면 전체(`w`×`h` 점)용으로 만듦 (`w` 0 = 끔, MSX 그림 자리로). [`Mp4Engine::set_overlay`] 가 켜져 있을 때만
    fn set_full(&mut self, _w: u32, _h: u32) {}
    /// 겹쳐 그릴 큰 그림을 만들 수 있는 엔진인가 (일꾼 해독 길 + 그림 자리). 일꾼 코어가 실제로 있는지는 부르는 쪽이 봄
    fn can_overlay(&self) -> bool {
        false
    }
    /// 화질 보정 켬
    fn set_enhance(&mut self, _on: bool) {}
    /// 연 영상의 (가로, 세로, 그림 수, 초당 그림 수×100) — 기록용
    fn video_info(&self) -> (u32, u32, u32, u32) {
        (0, 0, 0, 0)
    }
    /// 지금 그림을 화면에 써 넣은 직후에 부름: 겹쳐 그릴 그림을 함께 잡아 둠
    fn latch(&mut self) {}
    /// VDP 가 아닌 곳으로 내보내는 영상: 화면 번호(V9990 13·14, 카트리지 자체 화면 15)와 V9990 그림의 가로 점 수(15 는 0). 연 뒤에 부름
    fn set_v9(&mut self, _scr: i32, _w: u32) {}
    /// [`Mp4Engine::latch`] 의 V9990 판: `rgb` = 방금 V9990 에 쓴 그림(가로 × [`V9_LINES`]), [`V9_VIDEO`] 가 선 점이 영상
    fn latch_v9(&mut self, _rgb: &[u32]) {}
    /// 겹쳐 그릴 그림 (없으면 `None`)
    fn overlay(&self) -> Option<Overlay<'_>> {
        None
    }
    fn audio_open(&mut self, rd: &mut dyn Mp4Read) -> bool;
    /// 다음 소리 덩어리의 자료가 와 있는가 (아니면 받아 두기만 걸고 `false` — `audio_next` 를 다음에)
    fn audio_ready(&mut self, _rd: &mut dyn Mp4Read) -> bool {
        true
    }
    /// 다음 소리 덩어리: (표본, 프레임 수, 채널 수, 샘플율). 끝이면 `None`
    fn audio_next(&mut self, rd: &mut dyn Mp4Read) -> Option<(&[i16], u32, u32, u32)>;
    fn audio_seek(&mut self, t_ms: u32) -> u32;
    fn audio_close(&mut self);
}

/// 영상 해독기 `D` 와 AAC 해독기 `A` 를 단 실제 엔진
pub struct Mp4Play<'a, D: H264Dec, A: AacDec> {
    v: Video<'a, D>,
    au: Audio<'a, A>,
    /// 일꾼이 쥔 동안에도 물을 수 있게 따로 적어 두는 값
    len: u32,
    end: bool,
    /// 미리 읽기가 이어서 실패한 수 (한 번의 실패로 영상을 끝내지 않으려고)
    bad: u8,
    mi_copy: Mp4Info,
    fsize: u32,
    opened: bool,
    front: Option<Front<'a>>,
    /// 겹쳐 그릴 자리 (MSX 그림 칸의 가로·세로, 그 세로의 줄 수), 화질 보정
    ov_want: (u32, u32, u32),
    /// 화면 전체용으로 만들 크기 (0 = 끔)
    full_want: (u32, u32),
    enh: bool,
    /// 열 때 표를 큰 덩어리로 읽어 두는 자리 ([`OPEN_BYTES`])
    cache: Option<(&'a mut [u8], Memo)>,
    scr: Option<i32>,
    /// V9990 으로 내보내는 영상의 가로 점 수 (0 = 아님)
    v9: u32,
}

impl<'a, D: H264Dec, A: AacDec> Mp4Play<'a, D, A> {
    /// 겹쳐 그리기 자리: `pix` 는 [`crate::hipic::HI_PIXELS`] 점, `key` 는 MSX 그림 바이트(256×212 이상)
    pub fn set_front(&mut self, pix: &'a mut [u32], key: &'a mut [u8]) {
        self.front = Some(Front { pix, key, meta: None, seq: 0 });
    }

    /// 열 때 쓰는 읽기 기억 자리 ([`OPEN_BYTES`] 바이트). 표를 2 KiB 씩 USB 에서 읽느라 오래 걸리던 것을 32 KiB 덩어리로 받음
    pub fn set_open_cache(&mut self, buf: &'a mut [u8]) {
        if buf.len() >= OPEN_BYTES {
            self.cache = Some((buf, Memo::new()));
        }
    }

    /// 겹칠 것을 버림 (새 파일·자리 옮김·끔): 일꾼 쪽의 큰 그림도 낡은 것으로
    fn drop_front(&mut self) {
        if let Some(f) = &mut self.front {
            f.meta = None;
        }
        if !self.busy()
            && let Video::Bg(j, _) = &mut self.v
        {
            j.hi_have = (0, 0, false);
        }
    }

    pub fn new(p: Player<'a, D>, au: Audio<'a, A>) -> Self {
        Self { v: Video::Own(p), au, len: 0, end: false, bad: 0, mi_copy: Mp4Info::default(), fsize: 0, opened: false, front: None, ov_want: (0, 0, 0), full_want: (0, 0), enh: false, cache: None, scr: None, v9: 0 }
    }

    /// 일꾼 코어에서 해독하는 엔진
    pub fn new_bg(job: &'a mut VideoJob<'a, D>, au: Audio<'a, A>) -> Self {
        let state = job.state;
        Self { v: Video::Bg(job, state), au, len: 0, end: false, bad: 0, mi_copy: Mp4Info::default(), fsize: 0, opened: false, front: None, ov_want: (0, 0, 0), full_want: (0, 0), enh: false, cache: None, scr: None, v9: 0 }
    }

    fn busy(&self) -> bool {
        match &self.v {
            Video::Own(_) => false,
            Video::Bg(_, s) => matches!(s.load(Ordering::Acquire), QUEUED | RUNNING),
        }
    }

    /// 일꾼 일을 끝냄: 아직 안 잡혔으면 물리고, 하는 중이면 기다림. 거둔 뒤 [`Mp4Play::p`] 를 쓸 수 있음
    fn sync(&mut self) {
        if let Video::Bg(_, s) = &self.v {
            let s: &AtomicU8 = s;
            while s.compare_exchange(QUEUED, IDLE, Ordering::AcqRel, Ordering::Acquire) == Err(RUNNING) {
                core::hint::spin_loop();
            }
            s.store(IDLE, Ordering::Release);
        }
    }

    /// 재생기 (일꾼이 안 쥐고 있을 때만 `Some`)
    fn idle(&self) -> Option<&Player<'a, D>> {
        if self.busy() {
            return None;
        }
        Some(match &self.v {
            Video::Own(p) => p,
            Video::Bg(j, _) => &j.p,
        })
    }

    /// 재생기 (일꾼 일을 끝내고)
    fn p(&mut self) -> &mut Player<'a, D> {
        self.sync();
        match &mut self.v {
            Video::Own(p) => p,
            Video::Bg(j, _) => {
                j.p.set_limit(u32::MAX); // 물린 일이 남긴 제한
                &mut j.p
            }
        }
    }

    /// 화면에 나간 그림과 큰 그림을 함께 잡음. `v9` = V9990 에 쓴 그림
    fn latch_pic(&mut self, v9: Option<&[u32]>) {
        if self.busy() {
            return;
        }
        let v9w = self.v9;
        let (Video::Bg(j, _), Some(f)) = (&mut self.v, &mut self.front) else { return };
        let old = f.meta.take();
        let (w, h, full) = j.hi_have;
        let c = j.p.conv();
        let (scr, stride, lines, img): (i32, usize, usize, &[u8]) = if v9.is_some() {
            (self.scr.unwrap_or(0), v9w as usize / 8, V9_LINES as usize, &[])
        } else {
            let (scr, _, lines, stride, _) = c.dims();
            (scr, stride as usize, lines as usize, c.image())
        };
        let n = stride * lines;
        let px = (w * h) as usize;
        let Some(hi) = j.hi.as_mut() else { return };
        if w == 0 || self.ov_want.0 == 0 || n == 0 || n > f.key.len() || (v9.is_none() && n > img.len()) || px > f.pix.len() || px > hi.len() {
            return;
        }
        // 큰 그림은 옮겨 적지 않고 자리를 맞바꿈 (1920x1080 이면 8 MB). 이미 가져온 그림이면 갖고 있던 것 그대로
        if j.hi_taken {
            if old.is_none() {
                return;
            }
        } else {
            core::mem::swap(&mut f.pix, hi);
            j.hi_taken = true;
        }
        let key = &mut f.key[..n];
        if let Some(rgb) = v9 {
            // 영상이 놓인 네모 안에서 위에 아무것도 안 그린 점만 (띠는 V9990 그림 그대로 둠)
            key.fill(0);
            if let Some((x, y, tw, th)) = j.p.v9_box(v9w, V9_LINES) {
                for l in y as usize..(y + th) as usize {
                    let row = &rgb[l * v9w as usize..][..v9w as usize];
                    for d in x as usize..(x + tw) as usize {
                        if row[d] & V9_VIDEO != 0 {
                            key[l * stride + d / 8] |= 0x80 >> (d & 7);
                        }
                    }
                }
            }
        } else {
            key.copy_from_slice(&img[..n]);
        }
        f.seq = f.seq.wrapping_add(1);
        f.meta = Some((w, h, scr, stride as u32, lines as u32, full));
    }

    /// 재생기를 만진 뒤 길이·끝 표시를 적어 둠
    fn note(&mut self) {
        let p = self.p();
        let (len, end) = (p.len_ms(), p.ended());
        self.len = len;
        self.end = end;
    }
}

impl<D: H264Dec, A: AacDec> core::fmt::Debug for Mp4Play<'_, D, A> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mp4Play").field("opened", &self.opened).finish_non_exhaustive()
    }
}

impl<D: H264Dec + Send, A: AacDec> Mp4Engine for Mp4Play<'_, D, A> {
    #[allow(clippy::too_many_arguments)]
    fn open(&mut self, rd: &mut dyn Mp4Read, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.fsize = fsize;
        self.sync();
        self.drop_front();
        let mut cache = self.cache.take();
        let p = self.p();
        let e = match &mut cache {
            Some((arena, memo)) => {
                memo.clear(); // 다른 파일
                p.open(&mut MemoRd { inner: rd, arena: [arena, &mut []], memo, fsize }, fsize, scr, lines, fit, dither, maxfps)
            }
            None => p.open(rd, fsize, scr, lines, fit, dither, maxfps),
        };
        self.mi_copy = p.mi.clone();
        self.cache = cache;
        self.opened = e == 0;
        self.scr = self.opened.then_some(scr);
        self.v9 = 0;
        self.note();
        e
    }
    fn why(&self) -> i32 {
        self.idle().map_or(0, Player::why)
    }
    fn close(&mut self) {
        self.au.close();
        self.sync();
        self.drop_front();
        self.p().close();
        self.note();
        self.opened = false;
        self.scr = None;
    }
    fn len_ms(&self) -> u32 {
        self.len
    }
    fn seek(&mut self, rd: &mut dyn Mp4Read, t_ms: u32) -> u32 {
        self.sync();
        self.drop_front();
        let r = self.p().seek(rd, t_ms);
        self.note();
        r
    }
    fn fps_restart(&mut self) {
        self.p().fps_restart();
    }
    fn seek_ahead(&mut self, rd: &mut dyn Mp4Read, now_ms: u32, t_ms: u32) -> u32 {
        self.sync();
        self.drop_front();
        let r = self.p().seek_ahead(rd, now_ms, t_ms);
        self.note();
        r
    }
    fn frame(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32) -> i32 {
        let r = self.p().frame(rd, t_ms, budget_ms);
        self.note();
        r
    }
    fn frame_par(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32, duo: Option<&dyn Duo>) -> i32 {
        let r = self.p().frame_par(rd, t_ms, budget_ms, duo);
        self.note();
        r
    }
    fn ended(&self) -> bool {
        self.end
    }
    fn bg_ready(&self) -> bool {
        matches!(self.v, Video::Bg(..))
    }
    fn bg_busy(&self) -> bool {
        self.busy()
    }
    fn bg_collect(&mut self) -> Option<i32> {
        let Video::Bg(j, s) = &mut self.v else { return None };
        if s.load(Ordering::Acquire) != DONE {
            return None;
        }
        s.store(IDLE, Ordering::Release);
        self.end = j.p.ended();
        Some(j.r)
    }
    fn bg_post(&mut self, rd: &mut dyn Mp4Read, t_ms: u32) -> Option<&mut dyn Job> {
        let Video::Bg(j, s) = &mut self.v else { return None };
        if !self.opened || s.load(Ordering::Acquire) != IDLE {
            return None;
        }
        let t = t_ms.saturating_add(LEAD_MS);
        let mut index = [0u32; BATCH];
        let (want, mut end) = j.p.upcoming(rd, t, &mut j.items, &mut index, j.stage.len());
        let mut at = 0usize;
        let mut n = want;
        for k in 0..want {
            let (off, len) = j.items[k];
            match rd.read_nb(off, &mut j.stage[at..at + len as usize]) {
                Some(true) => {
                    self.bad = 0;
                    at += len as usize;
                }
                Some(false) if self.bad < 8 => {
                    // USB 가 한 번 늦었을 수 있음: 받은 데까지만 풀고 다음 프레임에 다시 읽는다
                    self.bad += 1;
                    (n, end) = (k, index[k]);
                    break;
                }
                Some(false) => {
                    self.bad = 0;
                    j.p.fail_end();
                    self.end = true;
                    return None;
                }
                None => {
                    // 아직 USB 에서 안 옴: 받은 데까지만 (기다리지 않음)
                    (n, end) = (k, index[k]);
                    break;
                }
            }
        }
        if n == 0 && !j.p.needs_frame() {
            return None;
        }
        j.n = n;
        j.t = t;
        let (ow, oh, disp) = self.ov_want;
        // 열 때 넘긴 줄 수는 0 일 수 있음(= 192): 변환기가 실제로 만드는 줄 수를 씀
        let lines = j.p.conv().dims().2 as u32;
        let h = if self.v9 != 0 { oh } else { (oh * lines + disp / 2).checked_div(disp).unwrap_or(0) };
        j.v9 = self.v9;
        // 너무 큰 화면은 반으로 만들어 두 배로 늘여 겹침
        let full = ow > 0 && self.full_want.0 > 0;
        let (mut w, mut h) = if full { self.full_want } else { (ow, h) };
        if w as usize > crate::hipic::HI_MAXW || (w * h) as usize > crate::hipic::HI_PIXELS {
            (w, h) = (w / 2, h / 2);
        }
        let fits = self.front.is_some() && w as usize <= crate::hipic::HI_MAXW && (w * h) as usize <= crate::hipic::HI_PIXELS;
        j.hi_want = if fits && h > 0 { (w, h, full) } else { (0, 0, false) };
        j.p.set_enhance(self.enh);
        j.p.set_limit(end);
        s.store(QUEUED, Ordering::Release);
        Some(&mut **j)
    }
    fn bg_unpost(&mut self) {
        if let Video::Bg(j, s) = &mut self.v
            && s.compare_exchange(QUEUED, IDLE, Ordering::AcqRel, Ordering::Relaxed).is_ok()
        {
            j.p.set_limit(u32::MAX);
        }
    }
    fn video_info(&self) -> (u32, u32, u32, u32) {
        let m = &self.mi_copy;
        (u32::from(m.width), u32::from(m.height), m.nframes, m.fps100)
    }
    fn set_overlay(&mut self, w: u32, h: u32, disp_lines: u32) {
        self.ov_want = (w, h, disp_lines);
        if w == 0 {
            self.drop_front();
        }
    }
    fn set_full(&mut self, w: u32, h: u32) {
        self.full_want = (w, h);
    }
    fn can_overlay(&self) -> bool {
        self.front.is_some() && matches!(self.v, Video::Bg(..))
    }
    fn set_enhance(&mut self, on: bool) {
        self.enh = on;
    }
    fn latch(&mut self) {
        self.latch_pic(None);
    }
    fn set_v9(&mut self, scr: i32, w: u32) {
        self.v9 = w;
        self.scr = self.opened.then_some(scr);
    }
    fn latch_v9(&mut self, rgb: &[u32]) {
        if self.v9 != 0 && rgb.len() >= (self.v9 * V9_LINES) as usize {
            self.latch_pic(Some(rgb));
        }
    }
    fn overlay(&self) -> Option<Overlay<'_>> {
        let f = self.front.as_ref()?;
        let (w, h, scr, stride, lines, full) = f.meta?;
        Some(Overlay { pix: &f.pix[..(w * h) as usize], w, h, key: &f.key[..(stride * lines) as usize], scr, stride, lines, seq: f.seq, full })
    }
    fn video_scr(&self) -> Option<i32> {
        self.scr
    }
    fn pic(&self) -> Option<PicInfo> {
        if !self.opened {
            return None;
        }
        let c = self.idle()?.conv();
        let (scr, w, h, stride, npal) = c.dims();
        Some(PicInfo { scr, w, h, stride, npal, pal: c.pal })
    }
    fn image(&self) -> &[u8] {
        self.idle().map_or(&[], |p| p.conv().image())
    }
    fn set_raw(&mut self, raw: bool) {
        self.p().set_raw(raw);
    }
    fn set_fast(&mut self, fast: bool) {
        self.p().set_fast(fast);
    }
    fn set_skip_nonref(&mut self, on: bool) {
        self.p().set_skip_nonref(on);
    }
    fn rgb32(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32) -> bool {
        self.idle().is_some_and(|p| p.rgb32(dst, dw, dh, stride, quick, fill))
    }
    fn rgb32_par(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32, duo: Option<&dyn Duo>) -> bool {
        self.idle().is_some_and(|p| p.rgb32_par(dst, dw, dh, stride, quick, fill, duo))
    }
    #[allow(clippy::too_many_arguments)]
    fn open_memo(&mut self, rd: &mut dyn Mp4Read, memo: &mut Memo, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.fsize = fsize;
        let p = self.p();
        let e = p.open_memo(rd, memo, fsize, scr, lines, fit, dither, maxfps);
        self.mi_copy = p.mi.clone();
        self.opened = e == 0;
        self.scr = None;
        self.v9 = 0;
        self.note();
        e
    }
    fn set_soft_read(&mut self, on: bool) {
        self.p().set_soft_read(on);
    }
    fn luma_thumb(&self, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32)> {
        if !self.opened {
            return None;
        }
        self.idle()?.luma_thumb(dst, w, h, letterbox)
    }
    fn rgb_thumb(&self, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32, u32, u32)> {
        if !self.opened {
            return None;
        }
        self.idle()?.rgb_thumb(dst, w, h, letterbox)
    }
    fn audio_open(&mut self, rd: &mut dyn Mp4Read) -> bool {
        match &mut self.cache {
            // 열 때 받은 덩어리를 이어서 씀 (같은 파일)
            Some((arena, memo)) => self.au.open(&mut MemoRd { inner: rd, arena: [arena, &mut []], memo, fsize: self.fsize }, &self.mi_copy, self.fsize),
            None => self.au.open(rd, &self.mi_copy, self.fsize),
        }
    }
    fn audio_ready(&mut self, rd: &mut dyn Mp4Read) -> bool {
        self.au.ready(rd, self.fsize)
    }
    fn audio_next(&mut self, rd: &mut dyn Mp4Read) -> Option<(&[i16], u32, u32, u32)> {
        self.au.next(rd, self.fsize)
    }
    fn audio_seek(&mut self, t_ms: u32) -> u32 {
        self.au.seek(t_ms)
    }
    fn audio_close(&mut self) {
        self.au.close();
    }
}


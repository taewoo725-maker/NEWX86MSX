// made in Kim.T.W. 수정일 : 2026-12-20
//! MP4 재생 엔진 — `mmvid` 가 9.0.23 의 `mp4p_*` 함수들(`mp4play.c`)을 부르던 자리. 영상 해독기(`Player`)와 소리(`Audio`)를 한 상자로 묶어 `Mp4Engine` 으로 빌려 준다.
//! 파일은 호출마다 `Mp4Read` 로 받는다(USB 호스트가 틱마다 따로 오기 때문).

use crate::mp4audio::{AacDec, Audio};
use crate::mp4conv::Duo;
use crate::mp4info::Mp4Read;
pub use crate::mp4play::Memo;
use crate::mp4play::{H264Dec, Player};
use msx_types::Rgb32;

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
    fn audio_open(&mut self, rd: &mut dyn Mp4Read) -> bool;
    /// 다음 소리 덩어리: (표본, 프레임 수, 채널 수, 샘플율). 끝이면 `None`
    fn audio_next(&mut self, rd: &mut dyn Mp4Read) -> Option<(&[i16], u32, u32, u32)>;
    fn audio_seek(&mut self, t_ms: u32) -> u32;
    fn audio_close(&mut self);
}

/// 영상 해독기 `D` 와 AAC 해독기 `A` 를 단 실제 엔진
pub struct Mp4Play<'a, D: H264Dec, A: AacDec> {
    p: Player<'a, D>,
    au: Audio<'a, A>,
    fsize: u32,
    opened: bool,
}

impl<'a, D: H264Dec, A: AacDec> Mp4Play<'a, D, A> {
    pub fn new(p: Player<'a, D>, au: Audio<'a, A>) -> Self {
        Self { p, au, fsize: 0, opened: false }
    }
}

impl<D: H264Dec, A: AacDec> core::fmt::Debug for Mp4Play<'_, D, A> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Mp4Play").field("opened", &self.opened).finish_non_exhaustive()
    }
}

impl<D: H264Dec, A: AacDec> Mp4Engine for Mp4Play<'_, D, A> {
    #[allow(clippy::too_many_arguments)]
    fn open(&mut self, rd: &mut dyn Mp4Read, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.fsize = fsize;
        let e = self.p.open(rd, fsize, scr, lines, fit, dither, maxfps);
        self.opened = e == 0;
        e
    }
    fn why(&self) -> i32 {
        self.p.why()
    }
    fn close(&mut self) {
        self.au.close();
        self.p.close();
        self.opened = false;
    }
    fn len_ms(&self) -> u32 {
        self.p.len_ms()
    }
    fn seek(&mut self, rd: &mut dyn Mp4Read, t_ms: u32) -> u32 {
        self.p.seek(rd, t_ms)
    }
    fn frame(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32) -> i32 {
        self.p.frame(rd, t_ms, budget_ms)
    }
    fn frame_par(&mut self, rd: &mut dyn Mp4Read, t_ms: u32, budget_ms: u32, duo: Option<&dyn Duo>) -> i32 {
        self.p.frame_par(rd, t_ms, budget_ms, duo)
    }
    fn ended(&self) -> bool {
        self.p.ended()
    }
    fn pic(&self) -> Option<PicInfo> {
        if !self.opened {
            return None;
        }
        let c = self.p.conv();
        let (scr, w, h, stride, npal) = c.dims();
        Some(PicInfo { scr, w, h, stride, npal, pal: c.pal })
    }
    fn image(&self) -> &[u8] {
        self.p.conv().image()
    }
    fn set_raw(&mut self, raw: bool) {
        self.p.set_raw(raw);
    }
    fn set_fast(&mut self, fast: bool) {
        self.p.set_fast(fast);
    }
    fn set_skip_nonref(&mut self, on: bool) {
        self.p.set_skip_nonref(on);
    }
    fn rgb32(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32) -> bool {
        self.p.rgb32(dst, dw, dh, stride, quick, fill)
    }
    fn rgb32_par(&self, dst: &mut [Rgb32], dw: i32, dh: i32, stride: usize, quick: bool, fill: Rgb32, duo: Option<&dyn Duo>) -> bool {
        self.p.rgb32_par(dst, dw, dh, stride, quick, fill, duo)
    }
    #[allow(clippy::too_many_arguments)]
    fn open_memo(&mut self, rd: &mut dyn Mp4Read, memo: &mut Memo, fsize: u32, scr: i32, lines: i32, fit: i32, dither: i32, maxfps: i32) -> u8 {
        self.fsize = fsize;
        let e = self.p.open_memo(rd, memo, fsize, scr, lines, fit, dither, maxfps);
        self.opened = e == 0;
        e
    }
    fn set_soft_read(&mut self, on: bool) {
        self.p.set_soft_read(on);
    }
    fn luma_thumb(&self, dst: &mut [u8], w: u32, h: u32, letterbox: bool) -> Option<(u32, u32)> {
        if !self.opened {
            return None;
        }
        self.p.luma_thumb(dst, w, h, letterbox)
    }
    fn audio_open(&mut self, rd: &mut dyn Mp4Read) -> bool {
        self.au.open(rd, &self.p.mi, self.fsize)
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

// made in Kim.T.W. 수정일 : 2026-12-13
//! 실행 중 소리 저장·영상 녹화 틀 (U-9 — 9.0.23 `kernel/fe_state.inc` `rec_feed`/`rec_toggle`, `fe_video.inc` `vrec_*` 의 프레임 끝 훅).
//!
//! 쌓는 쪽(프레임마다 `feed`)과 끝내는 쪽(`capsave::audio_finish`/`video_finish`)을 이어 주는 상태 모음. 계산은 `msx_core::capture`(`WavRec`)·`msx_core::vidrec`(`VidRec`).
//! 버퍼는 처음 시작할 때 한 번 잡아 두고 다시 쓴다(`hal::uefi::alloc_pages` 는 돌려줄 수 없음). 서비스 모음 버퍼(`io_boot::STAGE`)보다 크면 한 번에 못 쓰므로 그 크기.
//! 영상은 한 장씩 메인 코어에서 압축한다(일꾼 코어 파이프라인은 실기 뒤 — 녹화 중에는 프레임이 조금 느려짐).

use hal::BspToken;
use msx_core::capture::WavRec;
use msx_core::vdp::Vdp;
use msx_core::vidrec::{self, VidRec};

/// 소리·영상 버퍼 크기 (서비스 모음 버퍼와 같게)
const BUF: usize = io_boot::STAGE;

/// 녹음·녹화 상태
pub struct Rec {
    /// 소리 저장 중이면 쌓은 상태
    pub wav: Option<WavRec>,
    wav_buf: Option<&'static mut [u8]>,
    /// 영상 녹화 중이면 쌓은 상태
    pub vid: Option<VidRec>,
    vid_buf: Option<&'static mut [u8]>,
    rgb: Option<&'static mut [u8]>,
    /// 두 번 이상 모았나(영상 한 장 사이의 소리 쌓는 자리)
    acc: [i16; 4096],
    acc_n: usize,
    frame_ctr: u32,
    step: u32,
    native: bool,
    /// 보이는 화면 전체를 담을 때 줄임 배수
    sc: u32,
    shot_raw: Option<&'static mut [u8]>,
    shot_png: Option<&'static mut [u8]>,
    /// 시험판: 녹음·녹화가 MSX 프레임마다 쓴 시간 (합, 가장 긴 것, 프레임 수 — TSC)
    pub cost: (u64, u64, u64),
}

/// 프레임 끝 훅의 결과: 버퍼가 가득 차서 저장하고 끝내야 하는 것
#[derive(Clone, Copy, Default)]
pub struct Full {
    pub audio: bool,
    pub video: bool,
}

impl Default for Rec {
    fn default() -> Self {
        Self::new()
    }
}

impl Rec {
    pub const fn new() -> Self {
        Self {
            wav: None,
            wav_buf: None,
            vid: None,
            vid_buf: None,
            rgb: None,
            acc: [0; 4096],
            acc_n: 0,
            frame_ctr: 0,
            step: 2,
            native: true,
            sc: 1,
            shot_raw: None,
            shot_png: None,
            cost: (0, 0, 0),
        }
    }

    /// 스크린샷 작업 자리 (원시 줄 `w × h × 3 + h` 바이트, PNG 최대 크기): 처음 부를 때 잡고 다시 쓴다. 메모리가 없으면 `None`
    pub fn shot_bufs(&mut self, t: &BspToken, w: u32, h: u32) -> Option<(&mut [u8], &mut [u8])> {
        let raw_len = (w as usize * 3 + 1) * h as usize + 64;
        if self.shot_raw.is_none() {
            self.shot_raw = hal::uefi::alloc_pages(t, raw_len, false);
            self.shot_png = hal::uefi::alloc_pages(t, msx_core::capture::png_max(raw_len), false);
        }
        match (self.shot_raw.as_deref_mut(), self.shot_png.as_deref_mut()) {
            (Some(a), Some(b)) => Some((a, b)),
            _ => None,
        }
    }

    /// 소리 저장 시작. 메모리가 없으면 `false`
    pub fn start_audio(&mut self, t: &BspToken, stereo: bool) -> bool {
        if self.wav_buf.is_none() {
            self.wav_buf = hal::uefi::alloc_pages(t, BUF, false);
        }
        if self.wav_buf.is_none() {
            return false;
        }
        self.wav = Some(WavRec { stereo, n: 0 });
        self.cost = (0, 0, 0);
        true
    }

    /// 소리 저장 끝: (쌓은 상태, 파일을 만들 버퍼). 저장 중이 아니면 `None`
    pub fn take_audio(&mut self) -> Option<(WavRec, &mut [u8])> {
        let w = self.wav.take()?;
        let b = self.wav_buf.as_deref_mut()?;
        Some((w, b))
    }

    /// 영상 녹화 시작 (`full` = 보이는 화면 전체, 아니면 MSX 화면만). 크기가 안 맞거나 메모리가 없으면 `false`
    pub fn start_video(&mut self, t: &BspToken, full: bool, disp_lines: u32, scr_w: u32, scr_h: u32) -> bool {
        let Some((w, h, sc)) = vidrec::dims(!full, disp_lines, scr_w, scr_h) else {
            return false;
        };
        if self.vid_buf.is_none() {
            self.vid_buf = hal::uefi::alloc_pages(t, BUF, false);
        }
        if self.rgb.is_none() {
            self.rgb = hal::uefi::alloc_pages(t, 2 << 20, false);
        }
        if self.vid_buf.is_none() || self.rgb.is_none() {
            return false;
        }
        self.native = !full;
        self.sc = sc;
        self.step = vidrec::step(!full, false, w, h);
        self.vid = Some(VidRec::new(w, h));
        self.acc_n = 0;
        self.frame_ctr = 0;
        self.cost = (0, 0, 0);
        true
    }

    /// 영상 녹화 끝: (쌓은 상태, 파일을 만들 버퍼). 녹화 중이 아니면 `None`
    pub fn take_video(&mut self) -> Option<(VidRec, &mut [u8])> {
        let v = self.vid.take()?;
        let b = self.vid_buf.as_deref_mut()?;
        Some((v, b))
    }

    /// MSX 가 한 프레임 돌 때마다 부른다 (일시 정지 중에는 부르지 않음). `mono` = 이번 프레임 모노 소리, `l`·`r` = 스테레오.
    /// `cam` = 영상 한 장을 채운 직후(압축 전) 부름 — 슈퍼임포즈 카메라 영상을 얹는 자리 (`(rgb, 폭, 높이)`, 2026-12-12)
    #[allow(clippy::too_many_arguments)]
    pub fn feed(
        &mut self,
        mono: &[i16],
        l: &[i16],
        r: &[i16],
        vdp: &Vdp<'_>,
        disp_lines: u32,
        stopped: bool,
        cam: &mut dyn FnMut(&mut [u8], u32, u32),
        (fb, fw, fh, bgr): (&[u32], u32, u32, bool),
    ) -> Full {
        let mut full = Full::default();
        if let (Some(w), Some(b)) = (self.wav.as_mut(), self.wav_buf.as_deref_mut()) {
            full.audio = w.feed(b, mono, l, r);
        }
        if let (Some(v), Some(b), Some(rgb)) = (
            self.vid.as_mut(),
            self.vid_buf.as_deref_mut(),
            self.rgb.as_deref_mut(),
        ) {
            let room = self.acc.len() - self.acc_n;
            let k = mono.len().min(room);
            self.acc[self.acc_n..self.acc_n + k].copy_from_slice(&mono[..k]);
            self.acc_n += k;
            self.frame_ctr += 1;
            if self.frame_ctr >= self.step {
                self.frame_ctr = 0;
                let (w, h) = (v.w, v.h);
                if self.native {
                    vidrec::fill_msx(vdp, disp_lines, stopped, w, h, rgb);
                    if !stopped {
                        cam(rgb, w, h);
                    }
                } else {
                    // 보이는 화면 그대로 (카메라 영상은 화면에 이미 얹혀 있음)
                    vidrec::fill_fb(fb, fw, fh, bgr, self.sc, w, h, rgb);
                }
                let ok = v.add_frame(b, rgb, &self.acc[..self.acc_n]);
                self.acc_n = 0;
                full.video = !ok;
            }
        }
        full
    }
}

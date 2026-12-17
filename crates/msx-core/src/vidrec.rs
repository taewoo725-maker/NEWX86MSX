// made in Kim.T.W. 수정일 : 2026-12-13
//! 영상 녹화 (MJPEG AVI) 만들기 (U-9, `A_VID_REC`) — 9.0.23 `kernel/fe_video.inc` 의 AVI 조립(`vrec_chunk`·`vrec_stop` 머리)과 화면 채우기 이식.
//!
//! 영상 = MJPEG(JPEG 4:4:4, 품질 80, [`crate::jpegw`]), 소리 = PCM 48 kHz 16비트 모노, 영상 한 장마다 그 사이 소리 한 덩이(끼워 넣기),
//! 두 프레임(큰 화면은 네 프레임)에 한 장. 녹화 중에는 메모리 버퍼에만 쌓고, 멈출 때 머리(앞 512 바이트)와 `idx1` 을 채워 한 번에 USB 에 쓴다.
//! 버퍼 맨 끝 [`IDX_BYTES`] 는 색인 자리. 파일 이름은 `Video/X86MSX_NNNN.avi` ([`crate::capture::numbered_name`]).
//! 일꾼(워커) 압축 파이프라인은 껍데기 몫(여기는 한 장씩 [`VidRec::add_frame`]).

use crate::capture::shot_line;
use crate::jpegw::encode_rgb;
use crate::vdp::{VDP_W, Vdp};

/// 앞 머리 자리 (hdrl + LIST movi 머리)
pub const HDR: usize = 512;
/// 색인 최대 개수 (영상 + 소리 덩이 합계)
pub const IDX_MAX: usize = 200_000;
/// 버퍼 끝의 색인 자리
pub const IDX_BYTES: usize = IDX_MAX * 16;
/// JPEG 품질
pub const QUALITY: i32 = 80;
/// 폴더·확장자
pub const DIR: &str = "Video";
pub const EXT: &str = ".avi";

fn le32(p: &mut [u8], v: u32) {
    p[..4].copy_from_slice(&v.to_le_bytes());
}
fn le16(p: &mut [u8], v: u32) {
    p[..2].copy_from_slice(&(v as u16).to_le_bytes());
}
fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

/// 녹화 크기 정하기 (9.0.23 `vrec_start_rec`): MSX 화면만 담을 때(`native`)는 512 × (줄 × 2), 아니면 보이는 화면을 가로 640 이하로 줄임
/// (9.0.23 은 960. 압축이 메인 코어라 960×536 은 2.4 배 걸려서 MSX 화면만 담을 때와 비슷한 크기로 — 2026-12-13).
/// 돌려줌 = (폭, 높이, 줄임 배수). 너무 작거나(64 미만) 크면(RGB 2 MiB 초과) `None`.
pub fn dims(native: bool, disp_lines: u32, scr_w: u32, scr_h: u32) -> Option<(u32, u32, u32)> {
    let (w, h, sc) = if native {
        let ln = if disp_lines == 0 { 192 } else { disp_lines };
        (VDP_W as u32 & !7, (ln * 2) & !7, 1)
    } else {
        let sc = scr_w.div_ceil(640).max(1);
        ((scr_w / sc) & !7, (scr_h / sc) & !7, sc)
    };
    (w >= 64 && h >= 64 && w * h * 3 <= (2 << 20)).then_some((w, h, sc))
}

/// 몇 프레임에 한 장 (9.0.23: 일꾼이 압축하는 MSX 원본 크기는 2, 큰 화면은 4, 그 밖에는 2)
pub fn step(native: bool, pipelined: bool, w: u32, h: u32) -> u32 {
    if native && pipelined {
        2
    } else if w * h > 200_000 {
        4
    } else {
        2
    }
}

/// 한 장 만들기 — MSX 화면만 (9.0.23 `vrec_fill_msx`): 화면 비율을 지켜 가운데에 놓고 나머지는 검정. `stopped` 면 전부 검정. `rgb` = `w × h × 3`.
pub fn fill_msx(v: &Vdp<'_>, disp_lines: u32, stopped: bool, w: u32, h: u32, rgb: &mut [u8]) {
    let row = w as usize * 3;
    let n = row * h as usize;
    if rgb.len() < n {
        return;
    }
    rgb[..n].fill(0);
    let lines = if disp_lines == 0 { 192 } else { disp_lines };
    let (sw, sh) = (VDP_W as u64, u64::from(lines) * 2);
    let mut dw = u64::from(w);
    let mut dh = dw * sh / sw;
    if dh > u64::from(h) {
        dh = u64::from(h);
        dw = dh * sw / sh;
    }
    let (x0, y0) = ((u64::from(w) - dw) / 2, (u64::from(h) - dh) / 2);
    if stopped || dw == 0 || dh == 0 {
        return;
    }
    let mut lb = [0u8; VDP_W * 3 + 8];
    let mut cur = u64::MAX;
    for y in 0..dh {
        let sy = y * sh / dh;
        if sy != cur {
            let ly = (sy / 2) as usize;
            let odd = (sy & 1) != 0 && v.line_eo[ly] != 0;
            shot_line(v, ly, odd, &mut lb);
            cur = sy;
        }
        let o = &mut rgb[(y0 + y) as usize * row + x0 as usize * 3..];
        for x in 0..dw {
            let q = (x * sw / dw) as usize * 3;
            let k = x as usize * 3;
            o[k..k + 3].copy_from_slice(&lb[q..q + 3]);
        }
    }
}

/// 한 장 만들기 — 보이는 화면 전체 (9.0.23 `vrec_fill` 의 `shot_full`): 프레임 버퍼 `fb`(`fw × fh`, 한 점 u32)를 `sc` 분의 1 로 줄임
/// (줄일 때는 가로 두 점 평균). `bgr` = 점이 `0x00RRGGBB`. 크기가 안 맞으면 검정.
#[allow(clippy::too_many_arguments)]
pub fn fill_fb(fb: &[u32], fw: u32, fh: u32, bgr: bool, sc: u32, w: u32, h: u32, rgb: &mut [u8]) {
    let (sc, w, h, fw) = (sc.max(1) as usize, w as usize, h as usize, fw as usize);
    let row = w * 3;
    if rgb.len() < row * h {
        return;
    }
    rgb[..row * h].fill(0);
    if w * sc > fw || h * sc > fh as usize || fb.len() < fw * fh as usize {
        return;
    }
    let near = usize::from(sc > 1);
    let (ri, bi) = if bgr { (16, 0) } else { (0, 16) };
    for (y, o) in rgb[..row * h].chunks_exact_mut(row).enumerate() {
        let src = &fb[y * sc * fw..y * sc * fw + fw];
        for (x, d) in o.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let (a, b) = (src[x * sc], src[x * sc + near]);
            let mix = |s: u32| ((((a >> s) & 255) + ((b >> s) & 255)) >> 1) as u8;
            d.copy_from_slice(&[mix(ri), mix(8), mix(bi)]);
        }
    }
}

/// 슈퍼임포즈(`SET VIDEO 2`) 의 비치는 점: 보이는 줄 `s` 의 512 점 가운데 바깥 영상이 비치는 점(색 번호 `& 15 == 0`)을 `clear` 에 적는다.
/// V9938 가로 조정(`line_adj`)만큼 밀고, 밀려 들어온 자리는 `border`(테두리색이 0 인가). 직접 색 줄(SCREEN 8·YJK)은 비치지 않음 = `false`.
/// 화면(껍데기 `screen::Over`)과 녹화가 같이 쓴다 — 둘이 어긋나지 않게 (2026-12-12). 하나라도 비치면 `true`.
pub fn line_mask(v: &Vdp<'_>, s: usize, border: bool, clear: &mut [bool; VDP_W]) -> bool {
    if v.line_direct[s] != 0 {
        return false;
    }
    let shift = if v.v9938 { ((i32::from(v.line_adj[s] & 15) ^ 7) - 7) * 2 } else { 0 };
    let line = v.line(s);
    let mut any = false;
    for (x, c) in clear.iter_mut().enumerate() {
        let from = x as i32 - shift;
        *c = if (0..VDP_W as i32).contains(&from) { line[from as usize] & 15 == 0 } else { border };
        any |= *c;
    }
    any
}

/// 녹화 한 장([`fill_msx`] 가 채운 `rgb`)에 바깥 영상(`cam` = `0x00RRGGBB`, `sw` × `sh`)을 얹는다 — 화면과 같은 규칙:
/// `mode` 1 = 비치는 점([`line_mask`])에만, 2 = 그림 칸 전부. 영상은 MSX 그림 칸 크기로 늘림. 0·`stopped`·크기가 안 맞으면 그대로.
#[allow(clippy::too_many_arguments)]
pub fn overlay(v: &Vdp<'_>, disp_lines: u32, mode: u8, stopped: bool, w: u32, h: u32, rgb: &mut [u8], cam: &[u32], (sw, sh): (usize, usize)) {
    let row = w as usize * 3;
    if mode == 0 || stopped || sw == 0 || sh == 0 || cam.len() < sw * sh || rgb.len() < row * h as usize {
        return;
    }
    let lines = if disp_lines == 0 { 192 } else { disp_lines };
    let (vw, vh) = (VDP_W as u64, u64::from(lines) * 2);
    let mut dw = u64::from(w);
    let mut dh = dw * vh / vw;
    if dh > u64::from(h) {
        dh = u64::from(h);
        dw = dh * vw / vh;
    }
    if dw == 0 || dh == 0 {
        return;
    }
    let (x0, y0) = ((u64::from(w) - dw) / 2, (u64::from(h) - dh) / 2);
    let border = v.backdrop() & 15 == 0;
    let mut clear = [true; VDP_W];
    let mut any = true;
    let mut cur = usize::MAX;
    for y in 0..dh {
        let ly = (y * vh / dh / 2) as usize;
        if ly != cur {
            cur = ly;
            any = mode == 2 || line_mask(v, ly, border, &mut clear);
        }
        if !any {
            continue;
        }
        let cy = (y as usize * sh / dh as usize).min(sh - 1);
        let src = &cam[cy * sw..(cy + 1) * sw];
        let o = &mut rgb[(y0 + y) as usize * row + x0 as usize * 3..];
        for x in 0..dw {
            if clear[(x * vw / dw) as usize] {
                let c = src[(x as usize * sw / dw as usize).min(sw - 1)];
                let k = x as usize * 3;
                o[k..k + 3].copy_from_slice(&[(c >> 16) as u8, (c >> 8) as u8, c as u8]);
            }
        }
    }
}

/// 녹화 상태 (버퍼는 부른 쪽이 줌: `[머리 512][movi 덩이들 …][색인 자리 IDX_BYTES]`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VidRec {
    /// 지금까지 쓴 바이트 (머리 포함)
    pub n: u32,
    pub frames: u32,
    pub samples: u32,
    pub idx_n: u32,
    pub w: u32,
    pub h: u32,
    pub maxchunk: u32,
    movi: u32,
}

impl VidRec {
    /// 녹화 시작 (`w`·`h` = [`dims`] 가 준 크기)
    pub fn new(w: u32, h: u32) -> Self {
        Self { n: HDR as u32, frames: 0, samples: 0, idx_n: 0, w, h, maxchunk: 0, movi: HDR as u32 - 4 }
    }

    /// 덩이 하나를 `n` 자리에 이어 붙이는 데 쓸 수 있는 한도 (색인·여유 뺀 것)
    fn limit(buf: &[u8]) -> usize {
        buf.len().saturating_sub(IDX_BYTES)
    }

    /// 9.0.23 `vrec_chunk`: `data`(`None` 이면 `n + 8` 자리에 이미 있음, 길이 `len`)를 `id` 덩이로 붙임. 모자라면 `false`
    fn chunk(&mut self, buf: &mut [u8], id: &[u8; 4], data: Option<&[u8]>, len: usize) -> bool {
        let need = 8 + len + (len & 1);
        if self.n as usize + need + 16 * (self.idx_n as usize + 2) + 64 > Self::limit(buf) || self.idx_n as usize >= IDX_MAX {
            return false;
        }
        let p = self.n as usize;
        buf[p..p + 4].copy_from_slice(id);
        le32(&mut buf[p + 4..], len as u32);
        if let Some(d) = data {
            buf[p + 8..p + 8 + len].copy_from_slice(&d[..len]);
        }
        if len & 1 != 0 {
            buf[p + 8 + len] = 0;
        }
        let at = buf.len() - IDX_BYTES + self.idx_n as usize * 16;
        le32(&mut buf[at..], fourcc(id));
        le32(&mut buf[at + 4..], 0x10);
        le32(&mut buf[at + 8..], self.n - self.movi);
        le32(&mut buf[at + 12..], len as u32);
        self.idx_n += 1;
        self.n += need as u32;
        self.maxchunk = self.maxchunk.max(len as u32);
        true
    }

    /// 한 장 + 그 사이 소리(`audio`, 모노 i16 표본)를 붙임: `rgb`(`w × h × 3`)를 JPEG 로 압축해 바로 버퍼에 둔다 (9.0.23 `vrec_frame` 끝부분).
    /// 모자라거나 압축이 안 되면 `false` (녹화를 멈출 때)
    pub fn add_frame(&mut self, buf: &mut [u8], rgb: &[u8], audio: &[i16]) -> bool {
        let dst = self.n as usize + 8;
        let used = dst + 16 * (self.idx_n as usize + 2) + 64 + audio.len() * 2 + 16;
        let room = Self::limit(buf).saturating_sub(used);
        let jl = if room > 1024 { encode_rgb(rgb, self.w as usize, self.h as usize, self.w as usize * 3, QUALITY, &mut buf[dst..dst + room.min(0x7FFF_FFFF)]) } else { 0 };
        self.emit(buf, jl, audio)
    }

    fn emit(&mut self, buf: &mut [u8], jl: usize, audio: &[i16]) -> bool {
        if jl == 0 || !self.chunk(buf, b"00dc", None, jl) {
            return false;
        }
        self.add_audio(buf, audio)
    }

    fn add_audio(&mut self, buf: &mut [u8], audio: &[i16]) -> bool {
        let mut tmp = [0u8; 8192];
        let n = audio.len().min(tmp.len() / 2);
        for (i, s) in audio[..n].iter().enumerate() {
            tmp[i * 2..i * 2 + 2].copy_from_slice(&s.to_le_bytes());
        }
        if !self.chunk(buf, b"01wb", Some(&tmp[..n * 2]), n * 2) {
            return false;
        }
        self.frames += 1;
        self.samples += n as u32;
        true
    }

    /// 9.0.23 `vrec_stop` 의 머리 조립: `idx1` 을 붙이고 앞 512 바이트에 AVI 머리를 씀. 돌려줌 = 파일 전체 길이, 한 장도 없으면 `None`.
    pub fn finish(&mut self, buf: &mut [u8]) -> Option<usize> {
        if self.frames == 0 {
            return None;
        }
        let movi_end = self.n;
        let n = self.n as usize;
        buf[n..n + 4].copy_from_slice(b"idx1");
        le32(&mut buf[n + 4..], self.idx_n * 16);
        let ix = buf.len() - IDX_BYTES;
        for i in 0..self.idx_n as usize {
            let (src, dst) = (ix + i * 16, n + 8 + i * 16);
            buf.copy_within(src..src + 16, dst);
        }
        let total = self.n + 8 + self.idx_n * 16;
        buf[..HDR].fill(0);
        let sr = if self.samples != 0 { self.samples } else { self.frames * 1600 };
        let us = u64::from(sr) * 1_000_000 / (48_000 * u64::from(self.frames));
        let (w, h, frames, maxchunk) = (self.w, self.h, self.frames, self.maxchunk);
        let b = &mut buf[..];
        let mut p = 0usize;
        b[p..p + 4].copy_from_slice(b"RIFF");
        le32(&mut b[p + 4..], total - 8);
        b[p + 8..p + 12].copy_from_slice(b"AVI ");
        p += 12;
        let hdrl = p;
        b[p..p + 4].copy_from_slice(b"LIST");
        b[p + 8..p + 12].copy_from_slice(b"hdrl");
        p += 12;
        b[p..p + 4].copy_from_slice(b"avih");
        le32(&mut b[p + 4..], 56);
        le32(&mut b[p + 8..], us as u32);
        le32(&mut b[p + 12..], (u64::from(movi_end - HDR as u32) * 1_000_000 / (us * u64::from(frames) + 1) + 1) as u32);
        le32(&mut b[p + 16..], 0);
        le32(&mut b[p + 20..], 0x10 | 0x100);
        le32(&mut b[p + 24..], frames);
        le32(&mut b[p + 28..], 0);
        le32(&mut b[p + 32..], 2);
        le32(&mut b[p + 36..], maxchunk + 8);
        le32(&mut b[p + 40..], w);
        le32(&mut b[p + 44..], h);
        p += 64;
        // 영상
        let mut sl = p;
        b[p..p + 4].copy_from_slice(b"LIST");
        b[p + 8..p + 12].copy_from_slice(b"strl");
        p += 12;
        b[p..p + 4].copy_from_slice(b"strh");
        le32(&mut b[p + 4..], 56);
        b[p + 8..p + 12].copy_from_slice(b"vids");
        b[p + 12..p + 16].copy_from_slice(b"MJPG");
        le32(&mut b[p + 28..], sr);
        le32(&mut b[p + 32..], frames * 48_000);
        le32(&mut b[p + 40..], frames);
        le32(&mut b[p + 44..], maxchunk + 8);
        le32(&mut b[p + 48..], 0xFFFF_FFFF);
        le16(&mut b[p + 60..], w);
        le16(&mut b[p + 62..], h);
        p += 64;
        b[p..p + 4].copy_from_slice(b"strf");
        le32(&mut b[p + 4..], 40);
        le32(&mut b[p + 8..], 40);
        le32(&mut b[p + 12..], w);
        le32(&mut b[p + 16..], h);
        le16(&mut b[p + 20..], 1);
        le16(&mut b[p + 22..], 24);
        b[p + 24..p + 28].copy_from_slice(b"MJPG");
        le32(&mut b[p + 28..], w * h * 3);
        p += 48;
        le32(&mut b[sl + 4..], (p - sl - 8) as u32);
        // 소리
        sl = p;
        b[p..p + 4].copy_from_slice(b"LIST");
        b[p + 8..p + 12].copy_from_slice(b"strl");
        p += 12;
        b[p..p + 4].copy_from_slice(b"strh");
        le32(&mut b[p + 4..], 56);
        b[p + 8..p + 12].copy_from_slice(b"auds");
        le32(&mut b[p + 28..], 2);
        le32(&mut b[p + 32..], 96_000);
        le32(&mut b[p + 40..], self.samples);
        le32(&mut b[p + 44..], maxchunk + 8);
        le32(&mut b[p + 48..], 0xFFFF_FFFF);
        le32(&mut b[p + 52..], 2);
        p += 64;
        b[p..p + 4].copy_from_slice(b"strf");
        le32(&mut b[p + 4..], 18);
        le16(&mut b[p + 8..], 1);
        le16(&mut b[p + 10..], 1);
        le32(&mut b[p + 12..], 48_000);
        le32(&mut b[p + 16..], 96_000);
        le16(&mut b[p + 20..], 2);
        le16(&mut b[p + 22..], 16);
        le16(&mut b[p + 24..], 0);
        p += 26;
        le32(&mut b[sl + 4..], (p - sl - 8) as u32);
        le32(&mut b[hdrl + 4..], (p - hdrl - 8) as u32);
        let junk_at = p;
        let movi_list = HDR - 12;
        b[p..p + 4].copy_from_slice(b"JUNK");
        le32(&mut b[p + 4..], (movi_list - junk_at - 8) as u32);
        b[movi_list..movi_list + 4].copy_from_slice(b"LIST");
        le32(&mut b[movi_list + 4..], movi_end - movi_list as u32 - 8);
        b[movi_list + 8..movi_list + 12].copy_from_slice(b"movi");
        Some(total as usize)
    }
}


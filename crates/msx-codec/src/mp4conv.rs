// made in Kim.T.W. 수정일 : 2026-12-30
//! MP4 해독 그림 → MSX 비트맵 (9.0.23 `mp4play.c` 의 "색 줄이기" 부분: `scale_to_rgb`·`make_pic`·`make_palette`·`quantize`·`quantize_yjk`).
//! 화면 크기로 줄이고(상자 평균, 위아래/좌우 검은 띠) → 3비트 RGB 512칸 히스토그램에서 팔레트(중앙값 자르기 + k-평균 2번) → 오차 확산(Floyd-Steinberg, SCREEN 8·12 는 자체 방식).
//! 팔레트는 새 것이 15% 넘게 좋아질 때만 바꿈(깜박임 방지). 해독기와 무관한 순수 정수 계산 — 해독 그림은 [`Pic`] 으로 받는다.
//! "빠른 화면 처리"(`mp4p_fast`, 기본 꺼짐)는 [`Conv::convert_fast`]. V9990 용 32비트 변환(`mp4p_rgb32`)은 [`crate::mp4play::Player::rgb32`].

#![allow(clippy::needless_range_loop, clippy::manual_checked_ops)] // 9.0.23 C 의 반복 모양을 그대로 따름

/// 그림 상자 최대 가로·세로 (SCREEN 7·8 가장 큰 것)
pub const MAXW: usize = 512;
pub const MAXH: usize = 212;

/// 해독 그림 (I420: Y 면 `mbw × mbh`, 이어서 U·V 면 `mbw/2 × mbh/2`) — 자른 곳 `cl, ct, cw, ch` (9.0.23 `P.yuv`·`P.mbw`·…)
pub struct Pic<'a> {
    pub yuv: &'a [u8],
    pub mbw: u32,
    pub mbh: u32,
    pub cw: u32,
    pub ch: u32,
    pub cl: u32,
    pub ct: u32,
}

/// 일을 나눠 다른 코어(일꾼)와 함께 하는 길 (구조조정 P6 영상 화면 변환 줄 띠 분담). 껍데기가 일꾼 코어 풀로 구현해 끼운다 — 이 크레이트는 코어도 스레드도 모른다.
/// 일꾼이 없으면 차례로 한다. **나뉜 일은 서로 다른 줄만 만지므로 결과는 혼자 할 때와 비트까지 같다** (시험 `split_*`).
pub trait Duo {
    /// `job` 은 일꾼 코어 하나에서, `main` 은 이 코어에서 **동시에** 하고 둘 다 끝나면 돌아온다. 일꾼이 없거나 바쁘면 차례로 한다.
    fn both(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut());
    /// 한꺼번에 일할 수 있는 코어 수(이 코어 포함). 3 이상이면 [`Duo::all`] 로 줄 띠를 셋 이상으로 가른다. 기본 2 = [`Duo::both`] 만
    fn lanes(&self) -> usize {
        2
    }
    /// `jobs` 를 코어 여럿에 나눠 하나씩 **모두** 돌리고 다 끝나면 돌아온다 (순서·어느 코어인지는 정해지지 않음). 기본은 이 코어에서 차례로
    fn all(&self, jobs: &mut [&mut (dyn FnMut() + Send)]) {
        for j in jobs.iter_mut() {
            j();
        }
    }
}

/// 이 줄 수·일 크기보다 작으면 나누지 않는다 (일꾼 깨우는 값이 일보다 큼). `work` = 원본 그림 점 수 (너비×높이)
const SPLIT_MIN_ROWS: usize = 48;
const SPLIT_MIN_WORK: u32 = 200_000;
/// 줄 띠 하나의 가장 적은 줄 수 / 가장 많은 띠 수 (띠가 너무 얇으면 일꾼을 깨우는 값이 더 큼)
const BAND_MIN_ROWS: usize = 24;
const MAX_BANDS: usize = 8;

// 시험 전용: 갈라 하는 줄 번호를 정함 (스레드마다)

/// `buf`(줄 간격 `stride`, `rows` 줄)를 위·아래 두 묶음으로 갈라 `f(첫 줄 번호, 줄 수, 조각)` 을 부른다 — 일꾼(`duo`)이 있고 일이 크면 아래 묶음은 일꾼 코어에서.
/// `wide` 이고 `duo` 가 코어 셋 이상을 내면([`Duo::lanes`]) 띠를 코어 수만큼(최대 8, 띠마다 24 줄 이상) 가른다 — 띠 하나가 스택을 많이 쓰면 `wide = false` (펌웨어가 준 일꾼 스택은 작을 수 있음).
/// `f` 가 줄마다 서로 기대지 않고 자기 조각만 만지면 어떻게 갈라도 결과가 같다.
#[inline(always)] // 혼자 하는 길에서 `f` 를 부름 없이 펴 넣어 옛 반복문과 같은 속도로
pub fn split_rows<T: Send, F: Fn(usize, usize, &mut [T]) + Sync>(duo: Option<&dyn Duo>, buf: &mut [T], stride: usize, rows: usize, work: u32, wide: bool, f: &F) {
    match duo {
        Some(d) if rows >= SPLIT_MIN_ROWS && work >= SPLIT_MIN_WORK && stride > 0 => split_rows_on(d, buf, stride, rows, wide, f),
        _ => f(0, rows, buf),
    }
}

/// [`split_rows`] 의 나누는 길 (혼자 하는 길과 떼어 `#[inline(always)]` 가 퍼지지 않게)
fn split_rows_on<T: Send, F: Fn(usize, usize, &mut [T]) + Sync>(d: &dyn Duo, buf: &mut [T], stride: usize, rows: usize, wide: bool, f: &F) {
    let bands = if wide { d.lanes().min(MAX_BANDS).min(rows / BAND_MIN_ROWS) } else { 2 };
    if bands >= 3 {
        // 줄을 `bands` 띠로 (띠마다 자기 조각만 가진 일 하나 — 띠 수만큼 `all` 에 넘김)
        let mut parts: [(usize, usize, &mut [T]); MAX_BANDS] = core::array::from_fn(|_| (0, 0, &mut [][..]));
        let (mut rest, mut y0) = (buf, 0usize);
        for (i, part) in parts.iter_mut().enumerate().take(bands) {
            let y1 = if i + 1 == bands { rows } else { rows * (i + 1) / bands };
            let cut = if i + 1 == bands { rest.len() } else { ((y1 - y0) * stride).min(rest.len()) };
            let (head, tail) = core::mem::take(&mut rest).split_at_mut(cut);
            *part = (y0, y1 - y0, head);
            rest = tail;
            y0 = y1;
        }
        let mut jobs = parts.map(|(y0, n, chunk)| move || f(y0, n, chunk));
        let mut refs = jobs.each_mut().map(|j| j as &mut (dyn FnMut() + Send));
        d.all(&mut refs[..bands]);
        return;
    }
    let mid = rows / 2;
    let (a, b) = buf.split_at_mut((mid * stride).min(buf.len()));
    d.both(&mut || f(mid, rows - mid, &mut *b), &mut || f(0, mid, &mut *a));
}

/// 화면 종류별 크기: (가로, 세로, 줄 바이트, 팔레트 칸 수) — `lines` = 192 또는 212 (9.0.23 `pic_dims`). 지원하지 않는 화면이면 `None`
pub fn pic_dims(scr: i32, lines: i32) -> Option<(i32, i32, i32, i32)> {
    let h = if lines == 212 { 212 } else { 192 };
    match scr {
        5 => Some((256, h, 128, 16)),
        6 => Some((512, h, 128, 4)),
        7 => Some((512, h, 256, 16)),
        8 | 12 => Some((256, h, 256, 0)),
        _ => None,
    }
}

const LV8: [u8; 8] = [0, 36, 73, 109, 146, 182, 219, 255];

fn clamp8(v: i32) -> i32 {
    v.clamp(0, 255)
}

pub(crate) fn yuv_to_rgb(y: i32, u: i32, v: i32, hd: bool, o: &mut [u8]) {
    let c = (y - 16) * 298;
    let d = u - 128;
    let e = v - 128;
    let (r, g, b) = if hd { ((c + 459 * e + 128) >> 8, (c - 55 * d - 136 * e + 128) >> 8, (c + 541 * d + 128) >> 8) } else { ((c + 409 * e + 128) >> 8, (c - 100 * d - 208 * e + 128) >> 8, (c + 516 * d + 128) >> 8) };
    o[0] = clamp8(r) as u8;
    o[1] = clamp8(g) as u8;
    o[2] = clamp8(b) as u8;
}

fn dist3(r1: i32, g1: i32, b1: i32, r2: i32, g2: i32, b2: i32) -> i32 {
    let (dr, dg, db) = (r1 - r2, g1 - g2, b1 - b2);
    2 * dr * dr + 4 * dg * dg + 3 * db * db
}

/// [`Conv::area`] 의 결과: 원본 `cl`·`ct` 부터 `sw`×`sh` 점이 화면(256×`hh`)의 `dx`·`dy` 부터 `dw`×`dh` 칸에 놓임
#[derive(Clone, Copy, Debug, Default)]
pub struct Area {
    pub cl: u32,
    pub ct: u32,
    pub sw: u32,
    pub sh: u32,
    pub dx: u32,
    pub dy: u32,
    pub dw: u32,
    pub dh: u32,
    pub hh: u32,
}

/// 변환 상태. 약 500 KB 라 호출 쪽이 0 으로 채운 메모리에 놓는다(모든 필드가 0 으로 유효).
pub struct Conv {
    scr: i32,
    w: i32,
    h: i32,
    stride: i32,
    npal: i32,
    fit: i32,
    dither: i32,
    pal_valid: bool,
    /// 지금 쓰는 팔레트 (3비트 RGB)
    pub pal: [[u8; 3]; 16],
    /// 이번 그림에서 팔레트가 바뀜
    pub pal_changed: bool,
    hist: [u32; 512],
    nn_lut: [u8; 32768],
    rgb: [u8; MAXW * MAXH * 3],
    img: [u8; MAXW * MAXH],
    er: [[[i16; 3]; MAXW + 2]; 2],
    ey: [[i16; MAXW + 2]; 2],
    /// 빠른 처리: 3비트 RGB 칸 → 팔레트 칸, 팔레트를 8프레임에 한 번 갱신하는 세는 수
    flut: [u8; 512],
    fast_n: u32,
}

impl Conv {
    /// 0 으로 채운 값 (시험·작은 곳용 — 500 KB 가 스택을 지나므로 큰 곳은 0 메모리에 직접 놓을 것)
    pub fn new() -> Self {
        Self {
            scr: 0,
            w: 0,
            h: 0,
            stride: 0,
            npal: 0,
            fit: 0,
            dither: 0,
            pal_valid: false,
            pal: [[0; 3]; 16],
            pal_changed: false,
            hist: [0; 512],
            nn_lut: [0; 32768],
            rgb: [0; MAXW * MAXH * 3],
            img: [0; MAXW * MAXH],
            er: [[[0; 3]; MAXW + 2]; 2],
            ey: [[0; MAXW + 2]; 2],
            flut: [0; 512],
            fast_n: 0,
        }
    }

    /// 새 영상을 열 때: 화면·줄 수·맞춤(0 가득 채움 / 1 비율 유지 / 2 늘림)·오차 확산(0~100). 지원하지 않는 화면이면 `false`
    pub fn open(&mut self, scr: i32, lines: i32, fit: i32, dither: i32) -> bool {
        let Some((w, h, stride, npal)) = pic_dims(scr, lines) else { return false };
        self.scr = scr;
        self.w = w;
        self.h = h;
        self.stride = stride;
        self.npal = npal;
        self.fit = fit;
        self.dither = dither.clamp(0, 100);
        self.pal_valid = false;
        self.pal = [[0; 3]; 16];
        self.pal_changed = false;
        true
    }

    /// 지금 열린 그림 모양: (화면, 가로, 세로, 줄 바이트, 팔레트 칸 수)
    pub fn dims(&self) -> (i32, i32, i32, i32, i32) {
        (self.scr, self.w, self.h, self.stride, self.npal)
    }

    /// 완성 그림 (줄 바이트 × 줄 수)
    pub fn image(&self) -> &[u8] {
        &self.img[..(self.stride * self.h) as usize]
    }

    /// 화면 점 크기 RGB (검은 띠 포함, 시험용)
    pub fn rgb(&self) -> &[u8] {
        &self.rgb[..(self.w * self.h * 3) as usize]
    }

    /// 원본에서 쓰는 곳과 화면(가로 256 · 세로 `hh` 칸)에서 놓이는 자리 — `fit` 에 따름 (0 가득 채움 · 1 비율 지킴 · 2 늘이기)
    pub fn area(&self, p: &Pic<'_>) -> Area {
        let (mut sw, mut sh, mut cl, mut ct) = (p.cw, p.ch, p.cl, p.ct);
        let hh = self.h as u32;
        let (dw, dh): (u32, u32);
        if self.fit == 2 {
            dw = 256;
            dh = hh;
        } else if self.fit == 0 {
            // 가득 채움: 화면 비율에 맞는 가운데 부분만
            let nw = sh * 256 / hh; // 화면 비율에서 sh 높이가 요구하는 가로
            if nw > sw {
                let nh = sw * hh / 256;
                ct += (sh - nh) / 2;
                sh = nh;
            } else {
                cl += (sw - nw) / 2;
                sw = nw;
            }
            if sw < 1 {
                sw = 1;
            }
            if sh < 1 {
                sh = 1;
            }
            dw = 256;
            dh = hh;
        } else {
            let (sw, sh) = (sw.max(1), sh.max(1));
            let a = 256 * sh;
            let b = hh * sw; // 가로 맞춤이면 dh = 256*sh/sw
            let (mut x, mut y);
            if a <= b {
                x = 256;
                y = 256 * sh / sw;
            } else {
                y = hh;
                x = hh * sw / sh;
            }
            if x < 1 {
                x = 1;
            }
            if y < 1 {
                y = 1;
            }
            dw = x;
            dh = y;
        }
        Area { cl, ct, sw, sh, dx: (256u32.wrapping_sub(dw)) / 2, dy: (hh.wrapping_sub(dh)) / 2, dw, dh, hh }
    }

    /// [`Conv::scale_to_rgb`] 를 줄 띠 둘로 갈라 일꾼과 함께 (`duo` 가 `None` 이면 혼자 — 결과는 같음)
    pub fn scale_to_rgb_par(&mut self, p: &Pic<'_>, duo: Option<&dyn Duo>) {
        let (w_i, h_i) = (self.w, self.h);
        let wx = w_i / if w_i > 256 { 2 } else { 1 }; // 256 기준 가로
        let hh = h_i as u32;
        let Area { cl, ct, sw, sh, dw, dh, .. } = self.area(p);
        let mul = w_i / wx; // 512 폭이면 2
        let dw_all = dw * mul as u32;
        let ox = (w_i as u32).wrapping_sub(dw_all) / 2;
        let oy = (hh).wrapping_sub(dh) / 2;
        let w_u = w_i as usize;
        self.rgb[..w_u * h_i as usize * 3].fill(0);
        let hd = sh >= 720;
        let mbw = p.mbw as usize;
        let ysz = mbw * p.mbh as usize;
        let (yp, rest) = p.yuv.split_at(ysz);
        let (up, vp) = rest.split_at((mbw / 2) * (p.mbh as usize / 2));
        let cwid = mbw / 2;
        let sx_step = (sw << 16) / dw_all;
        let sy_step = (sh << 16) / dh;
        let nx = (((sx_step + 0xFFFF) >> 16) as i32).clamp(1, 3);
        let ny = (((sy_step + 0xFFFF) >> 16) as i32).clamp(1, 3);
        // 구조조정 P6: 표본 자리(점마다 나눗셈 2번씩 18번)는 x·i 와 y·j 에만 기대므로 줄·열마다 한 번 표로 만든다 (같은 식 → 같은 값)
        let (nxu, nyu) = (nx as usize, ny as usize);
        let mut xs = [[0usize; 3]; MAXW];
        for x in 0..(dw_all as usize).min(MAXW) {
            let sx0 = x as u32 * sx_step;
            for i in 0..nxu {
                let mut sx = cl + ((sx0 + (sx_step * (2 * i as u32 + 1)) / (2 * nx as u32)) >> 16);
                if sx >= p.mbw {
                    sx = p.mbw - 1;
                }
                xs[x][i] = sx as usize;
            }
        }
        let cnt = nx * ny;
        // 줄 띠 분담: 출력 줄 `oy..oy+dh` 는 `rgb` 에서 이어진 칸이고 줄마다 서로 기대지 않는다
        let work = p.cw.saturating_mul(p.ch);
        let rows = dh as usize;
        let band = &mut self.rgb[oy as usize * w_u * 3..(oy as usize + rows) * w_u * 3];
        let (ox, wide) = (ox as usize, dw_all as usize);
        split_rows(duo, band, w_u * 3, rows, work, true, &|y0, n, chunk| {
            for r in 0..n {
                let y = (y0 + r) as u32;
                let base = (r * w_u + ox) * 3;
                let sy0 = y * sy_step;
                let mut ys = [0usize; 3];
                for (j, v) in ys.iter_mut().enumerate().take(nyu) {
                    let mut sy = ct + ((sy0 + (sy_step * (2 * j as u32 + 1)) / (2 * ny as u32)) >> 16);
                    if sy >= p.mbh {
                        sy = p.mbh - 1;
                    }
                    *v = sy as usize;
                }
                for x in 0..wide {
                    let (mut sy_acc, mut su, mut sv) = (0i32, 0i32, 0i32);
                    for &sy in &ys[..nyu] {
                        let (yrow, crow) = (sy * mbw, (sy >> 1) * cwid);
                        for &sx in &xs[x][..nxu] {
                            sy_acc += i32::from(yp[yrow + sx]);
                            su += i32::from(up[crow + (sx >> 1)]);
                            sv += i32::from(vp[crow + (sx >> 1)]);
                        }
                    }
                    let o = base + x * 3;
                    yuv_to_rgb(sy_acc / cnt, su / cnt, sv / cnt, hd, &mut chunk[o..o + 3]);
                }
            }
        });
    }

    fn pal_error(&self, pal: &[[u8; 3]], n: usize) -> u64 {
        let mut e = 0u64;
        for b in 0..512usize {
            if self.hist[b] == 0 {
                continue;
            }
            let (r, g, bl) = ((b >> 6) as i32, ((b >> 3) & 7) as i32, (b & 7) as i32);
            let mut best = 0x7FFF_FFFFi32;
            for p in pal.iter().take(n) {
                let d = dist3(r, g, bl, i32::from(p[0]), i32::from(p[1]), i32::from(p[2]));
                if d < best {
                    best = d;
                }
            }
            e += best as u64 * u64::from(self.hist[b]);
        }
        e
    }

    /// 팔레트 만들기: 3비트 RGB 512칸 히스토그램 → 중앙값 자르기 → k-평균 2번 (9.0.23 `make_palette`)
    fn make_palette(&self, out: &mut [[u8; 3]; 16], n: usize) {
        let mut idx = [0u16; 512];
        let mut m = 0usize;
        for b in 0..512usize {
            if self.hist[b] != 0 {
                idx[m] = b as u16;
                m += 1;
            }
        }
        if m == 0 {
            for o in out.iter_mut().take(n) {
                *o = [0; 3];
            }
            return;
        }
        let (mut lo, mut hi) = ([0usize; 16], [0usize; 16]);
        let mut nb = 1usize;
        hi[0] = m;
        while nb < n {
            let mut bi: i32 = -1;
            let mut bv = 0u64;
            for k in 0..nb {
                // 분산이 가장 큰 상자
                if hi[k] - lo[k] < 2 {
                    continue;
                }
                let (mut w, mut sr, mut sg, mut sb, mut v) = (0u64, 0u64, 0u64, 0u64, 0u64);
                for &ix in &idx[lo[k]..hi[k]] {
                    let c = u64::from(self.hist[usize::from(ix)]);
                    let b = usize::from(ix);
                    w += c;
                    sr += c * (b >> 6) as u64;
                    sg += c * ((b >> 3) & 7) as u64;
                    sb += c * (b & 7) as u64;
                }
                if w == 0 {
                    continue;
                }
                for &ix in &idx[lo[k]..hi[k]] {
                    let c = u64::from(self.hist[usize::from(ix)]);
                    let b = usize::from(ix) as i32;
                    v += c * dist3(b >> 6, (b >> 3) & 7, b & 7, (sr / w) as i32, (sg / w) as i32, (sb / w) as i32) as u64;
                }
                if bi < 0 || v > bv {
                    bi = k as i32;
                    bv = v;
                }
            }
            if bi < 0 {
                break;
            }
            let bi = bi as usize;
            // 가장 넓게 퍼진 축으로 정렬해 가중치 중앙에서 자름
            let (mut rmin, mut rmax, mut gmin, mut gmax, mut bmin, mut bmax) = (7i32, 0i32, 7i32, 0i32, 7i32, 0i32);
            for &ix in &idx[lo[bi]..hi[bi]] {
                let b = i32::from(ix);
                let (r, g, bl) = (b >> 6, (b >> 3) & 7, b & 7);
                rmin = rmin.min(r);
                rmax = rmax.max(r);
                gmin = gmin.min(g);
                gmax = gmax.max(g);
                bmin = bmin.min(bl);
                bmax = bmax.max(bl);
            }
            let ax = if (rmax - rmin) * 2 >= (gmax - gmin) * 3 {
                if (rmax - rmin) * 2 >= (bmax - bmin) * 2 { 0 } else { 2 }
            } else if (gmax - gmin) * 3 >= (bmax - bmin) * 2 {
                1
            } else {
                2
            };
            let key = |b: u16| -> u16 {
                match ax {
                    0 => b >> 6,
                    1 => (b >> 3) & 7,
                    _ => b & 7,
                }
            };
            for a in lo[bi] + 1..hi[bi] {
                // 삽입 정렬 (칸이 많아야 512)
                let t = idx[a];
                let mut j = a as i32 - 1;
                while j >= lo[bi] as i32 && key(idx[j as usize]) > key(t) {
                    idx[(j + 1) as usize] = idx[j as usize];
                    j -= 1;
                }
                idx[(j + 1) as usize] = t;
            }
            let tot: u64 = idx[lo[bi]..hi[bi]].iter().map(|&ix| u64::from(self.hist[usize::from(ix)])).sum();
            let mut acc = 0u64;
            let mut cut = lo[bi] + 1;
            for j in lo[bi]..hi[bi] - 1 {
                acc += u64::from(self.hist[usize::from(idx[j])]);
                cut = j + 1;
                if acc * 2 >= tot {
                    break;
                }
            }
            if cut <= lo[bi] {
                cut = lo[bi] + 1;
            }
            if cut >= hi[bi] {
                cut = hi[bi] - 1;
            }
            let mut k = nb;
            while k > bi + 1 {
                lo[k] = lo[k - 1];
                hi[k] = hi[k - 1];
                k -= 1;
            }
            lo[bi + 1] = cut;
            hi[bi + 1] = hi[bi];
            hi[bi] = cut;
            nb += 1;
        }
        for k in 0..n {
            if k >= nb {
                out[k] = out[k % nb];
                continue;
            }
            let (mut w, mut sr, mut sg, mut sb) = (0u64, 0u64, 0u64, 0u64);
            for &ix in &idx[lo[k]..hi[k]] {
                let c = u64::from(self.hist[usize::from(ix)]);
                let b = usize::from(ix);
                w += c;
                sr += c * (b >> 6) as u64;
                sg += c * ((b >> 3) & 7) as u64;
                sb += c * (b & 7) as u64;
            }
            out[k] = [((sr + w / 2) / w) as u8, ((sg + w / 2) / w) as u8, ((sb + w / 2) / w) as u8];
        }
        for _ in 0..2 {
            // k-평균
            let (mut w, mut sr, mut sg, mut sb) = ([0u64; 16], [0u64; 16], [0u64; 16], [0u64; 16]);
            for b in 0..512usize {
                if self.hist[b] == 0 {
                    continue;
                }
                let (r, g, bl) = ((b >> 6) as i32, ((b >> 3) & 7) as i32, (b & 7) as i32);
                let (mut best, mut bk) = (0x7FFF_FFFFi32, 0usize);
                for (k, o) in out.iter().enumerate().take(n) {
                    let d = dist3(r, g, bl, i32::from(o[0]), i32::from(o[1]), i32::from(o[2]));
                    if d < best {
                        best = d;
                        bk = k;
                    }
                }
                let hc = u64::from(self.hist[b]);
                w[bk] += hc;
                sr[bk] += hc * r as u64;
                sg[bk] += hc * g as u64;
                sb[bk] += hc * bl as u64;
            }
            for k in 0..n {
                if w[k] != 0 {
                    out[k] = [((sr[k] + w[k] / 2) / w[k]) as u8, ((sg[k] + w[k] / 2) / w[k]) as u8, ((sb[k] + w[k] / 2) / w[k]) as u8];
                }
            }
        }
    }

    /// 5비트 RGB → 가장 가까운 팔레트 칸 (0..255 입력)
    fn nn_find(&mut self, r: i32, g: i32, b: i32) -> i32 {
        let key = ((r >> 3) << 10 | (g >> 3) << 5 | (b >> 3)) as usize;
        let v = self.nn_lut[key];
        if v != 0xFF {
            return i32::from(v);
        }
        let (rr, gg, bb) = ((r & 0xF8) | 4, (g & 0xF8) | 4, (b & 0xF8) | 4);
        let (mut best, mut bk) = (0x7FFF_FFFFi32, 0usize);
        for k in 0..self.npal as usize {
            let dr = rr - i32::from(LV8[usize::from(self.pal[k][0])]);
            let dg = gg - i32::from(LV8[usize::from(self.pal[k][1])]);
            let db = bb - i32::from(LV8[usize::from(self.pal[k][2])]);
            let d = 2 * dr * dr + 4 * dg * dg + 3 * db * db;
            if d < best {
                best = d;
                bk = k;
            }
        }
        self.nn_lut[key] = bk as u8;
        bk as i32
    }

    fn quantize(&mut self) {
        let (w, h, scr) = (self.w as usize, self.h as usize, self.scr);
        for e in self.er.iter_mut() {
            for p in e.iter_mut() {
                *p = [0; 3];
            }
        }
        self.img.fill(0);
        let mut cur = 0usize;
        let stride = self.stride as usize;
        for y in 0..h {
            let nxt = cur ^ 1;
            for p in self.er[nxt].iter_mut() {
                *p = [0; 3];
            }
            for x in 0..w {
                let o = (y * w + x) * 3;
                let px = [i32::from(self.rgb[o]), i32::from(self.rgb[o + 1]), i32::from(self.rgb[o + 2])];
                let er = self.er[cur][x + 1];
                let r = clamp8(px[0] + i32::from(er[0]) / 16);
                let g = clamp8(px[1] + i32::from(er[1]) / 16);
                let b = clamp8(px[2] + i32::from(er[2]) / 16);
                let (qr, qg, qb);
                if scr == 8 {
                    let (gr, rr, bb) = (g >> 5, r >> 5, b >> 6);
                    let code = gr << 5 | rr << 2 | bb;
                    qr = i32::from(LV8[rr as usize]);
                    qg = i32::from(LV8[gr as usize]);
                    qb = bb * 85;
                    self.img[y * stride + x] = code as u8;
                } else {
                    let code = self.nn_find(r, g, b);
                    let pc = self.pal[code as usize];
                    qr = i32::from(LV8[usize::from(pc[0])]);
                    qg = i32::from(LV8[usize::from(pc[1])]);
                    qb = i32::from(LV8[usize::from(pc[2])]);
                    let dst = &mut self.img[y * stride..];
                    if scr == 5 || scr == 7 {
                        if x & 1 != 0 {
                            dst[x >> 1] |= code as u8;
                        } else {
                            dst[x >> 1] = (code << 4) as u8;
                        }
                    } else {
                        dst[x >> 2] |= (code << (6 - 2 * (x & 3))) as u8;
                    }
                }
                let d = self.dither;
                let e0 = (r - qr) * d / 100;
                let e1 = (g - qg) * d / 100;
                let e2 = (b - qb) * d / 100;
                // Floyd-Steinberg (7 3 5 1)/16
                let es = [e0, e1, e2];
                for c in 0..3 {
                    self.er[cur][x + 2][c] = self.er[cur][x + 2][c].wrapping_add((es[c] * 7) as i16);
                    self.er[nxt][x][c] = self.er[nxt][x][c].wrapping_add((es[c] * 3) as i16);
                    self.er[nxt][x + 1][c] = self.er[nxt][x + 1][c].wrapping_add((es[c] * 5) as i16);
                    self.er[nxt][x + 2][c] = self.er[nxt][x + 2][c].wrapping_add(es[c] as i16);
                }
            }
            cur = nxt;
        }
    }

    /// SCREEN 12 (YJK): 점마다 Y(5비트), 4점 묶음이 K·J 6비트 부호를 공유. 오차 확산은 밝기(Y)에만 (9.0.23 `quantize_yjk`)
    fn quantize_yjk(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        for e in self.ey.iter_mut() {
            e.fill(0);
        }
        self.img.fill(0);
        let mut cur = 0usize;
        let stride = self.stride as usize;
        for y in 0..h {
            let nxt = cur ^ 1;
            self.ey[nxt].fill(0);
            let mut x0 = 0usize;
            while x0 < w {
                let (mut yq, mut sj, mut sk) = ([0i32; 4], 0i32, 0i32);
                for i in 0..4 {
                    let x = x0 + i;
                    let o = (y * w + x) * 3;
                    let (r, g, b) = (i32::from(self.rgb[o]), i32::from(self.rgb[o + 1]), i32::from(self.rgb[o + 2]));
                    let yn = 4 * b + 2 * r + g + i32::from(self.ey[cur][x + 1]) / 16; // 0..1785 (= 8 × Y8)
                    let y5 = ((yn * 31 + 1020) / 2040).clamp(0, 31);
                    let e = (yn - (y5 * 2040 + 15) / 31) * self.dither / 100;
                    self.ey[cur][x + 2] = self.ey[cur][x + 2].wrapping_add((e * 7) as i16);
                    self.ey[nxt][x] = self.ey[nxt][x].wrapping_add((e * 3) as i16);
                    self.ey[nxt][x + 1] = self.ey[nxt][x + 1].wrapping_add((e * 5) as i16);
                    self.ey[nxt][x + 2] = self.ey[nxt][x + 2].wrapping_add(e as i16);
                    yq[i] = y5;
                    sj += (r * 31 + 127) / 255 - y5;
                    sk += (g * 31 + 127) / 255 - y5;
                }
                let mut j = (sj + if sj >= 0 { 2 } else { -2 }) / 4;
                let mut k = (sk + if sk >= 0 { 2 } else { -2 }) / 4;
                j = j.clamp(-32, 31);
                k = k.clamp(-32, 31);
                j &= 63;
                k &= 63;
                let dst = &mut self.img[y * stride..];
                dst[x0] = (yq[0] << 3 | (k & 7)) as u8;
                dst[x0 + 1] = (yq[1] << 3 | (k >> 3)) as u8;
                dst[x0 + 2] = (yq[2] << 3 | (j & 7)) as u8;
                dst[x0 + 3] = (yq[3] << 3 | (j >> 3)) as u8;
                x0 += 4;
            }
            cur = nxt;
        }
    }

    /// RGB 그림 → 비트맵·팔레트 (9.0.23 `make_pic`)
    pub fn make_pic(&mut self) {
        self.pal_changed = false;
        if self.scr == 12 {
            self.quantize_yjk();
            return;
        }
        if self.scr != 8 {
            let n = self.npal as usize;
            self.hist.fill(0);
            let (w, h) = (self.w as usize, self.h as usize);
            let stepx = if w > 256 { 2 } else { 1 };
            for y in 0..h {
                let mut x = 0;
                while x < w {
                    let o = (y * w + x) * 3;
                    let (r, g, b) = (usize::from(self.rgb[o]), usize::from(self.rgb[o + 1]), usize::from(self.rgb[o + 2]));
                    self.hist[((r * 7 + 127) / 255) << 6 | ((g * 7 + 127) / 255) << 3 | ((b * 7 + 127) / 255)] += 1;
                    x += stepx;
                }
            }
            let mut np = [[0u8; 3]; 16];
            self.make_palette(&mut np, n);
            if !self.pal_valid {
                self.pal = np;
                self.pal_valid = true;
                self.pal_changed = true;
            } else {
                let eo = self.pal_error(&self.pal, n);
                let en = self.pal_error(&np, n);
                if en * 100 < eo * 85 {
                    self.pal = np;
                    self.pal_changed = true;
                }
            }
            if self.pal_changed {
                self.nn_lut.fill(0xFF);
            }
        }
        self.quantize();
    }

    /// 한 장을 처음부터 끝까지: 줄이기 + 색 줄이기
    pub fn convert(&mut self, p: &Pic<'_>) {
        self.convert_par(p, None);
    }

    /// [`Conv::convert`] 의 줄이기를 일꾼과 함께 (색 줄이기 `make_pic` 은 오차 확산이라 차례대로 — 메인 혼자)
    pub fn convert_par(&mut self, p: &Pic<'_>, duo: Option<&dyn Duo>) {
        self.scale_to_rgb_par(p, duo);
        self.make_pic();
    }

    /// "빠른 화면 처리"(`Mp4Fast=1`)로 한 장: 점마다 원본 한 점 + 순서 디더 (9.0.23 `fast_scale` + `fast_make_pic`)
    pub fn convert_fast(&mut self, p: &Pic<'_>) {
        self.fast_scale(p);
        self.fast_make_pic();
    }

    /// `scale_to_rgb` 와 같은 자리·크기, 점마다 원본 한 점 (평균 안 냄)
    fn fast_scale(&mut self, p: &Pic<'_>) {
        let (w_i, h_i) = (self.w, self.h);
        let wx = w_i / if w_i > 256 { 2 } else { 1 };
        let (mut sw, mut sh, mut cl, mut ct) = (p.cw, p.ch, p.cl, p.ct);
        let hh = h_i as u32;
        let (dw, dh): (u32, u32);
        if self.fit == 2 {
            dw = 256;
            dh = hh;
        } else if self.fit == 0 {
            let nw = sh * 256 / hh;
            if nw > sw {
                let nh = sw * hh / 256;
                ct += (sh - nh) / 2;
                sh = nh;
            } else {
                cl += (sw - nw) / 2;
                sw = nw;
            }
            sw = sw.max(1);
            sh = sh.max(1);
            dw = 256;
            dh = hh;
        } else {
            let (a, b) = (256 * sh, hh * sw);
            let (mut x, mut y);
            if a <= b {
                x = 256;
                y = 256 * sh / sw;
            } else {
                y = hh;
                x = hh * sw / sh;
            }
            x = x.max(1);
            y = y.max(1);
            dw = x;
            dh = y;
        }
        let mul = w_i / wx;
        let dw_all = dw * mul as u32;
        let ox = (w_i as u32).wrapping_sub(dw_all) / 2;
        let oy = hh.wrapping_sub(dh) / 2;
        let w_u = w_i as usize;
        self.rgb[..w_u * h_i as usize * 3].fill(0);
        let hd = sh >= 720;
        let mbw = p.mbw as usize;
        let ysz = mbw * p.mbh as usize;
        let (yp, rest) = p.yuv.split_at(ysz);
        let (up, vp) = rest.split_at((mbw / 2) * (p.mbh as usize / 2));
        let cwid = mbw / 2;
        let (sx_step, sy_step) = ((sw << 16) / dw_all, (sh << 16) / dh);
        let mut fxs = [0u16; MAXW];
        for x in 0..dw_all {
            let sx = cl + ((x * sx_step + sx_step / 2) >> 16);
            fxs[x as usize] = (if sx >= p.mbw { p.mbw - 1 } else { sx }) as u16;
        }
        for y in 0..dh {
            let base = ((oy + y) as usize * w_u + ox as usize) * 3;
            let mut sy = ct + ((y * sy_step + sy_step / 2) >> 16);
            if sy >= p.mbh {
                sy = p.mbh - 1;
            }
            let sy = sy as usize;
            for x in 0..dw_all as usize {
                let sx = usize::from(fxs[x]);
                let o = base + x * 3;
                yuv_to_rgb(i32::from(yp[sy * mbw + sx]), i32::from(up[(sy >> 1) * cwid + (sx >> 1)]), i32::from(vp[(sy >> 1) * cwid + (sx >> 1)]), hd, &mut self.rgb[o..o + 3]);
            }
        }
    }

    /// SCREEN 8: 3-3-2 + 순서 디더
    fn fast_quant8(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let (ag, ab) = (18 * self.dither / 100, 42 * self.dither / 100);
        self.img.fill(0);
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 3;
                let t = i32::from(BAYER4[y & 3][x & 3]) * 2 - 15;
                let (og, ob) = ((t * ag) >> 4, (t * ab) >> 4);
                let r = clamp8(i32::from(self.rgb[o]) + og);
                let g = clamp8(i32::from(self.rgb[o + 1]) + og);
                let b = clamp8(i32::from(self.rgb[o + 2]) + ob);
                self.img[y * self.stride as usize + x] = (fq(g, 7) << 5 | fq(r, 7) << 2 | fq(b, 3)) as u8;
            }
        }
    }

    /// SCREEN 5·6·7: 팔레트 조회표 + 순서 디더
    fn fast_quant_pal(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let amp = 40 * self.dither / 100;
        self.img.fill(0);
        for y in 0..h {
            let dst = y * self.stride as usize;
            for x in 0..w {
                let o = (y * w + x) * 3;
                let off = ((i32::from(BAYER4[y & 3][x & 3]) * 2 - 15) * amp) >> 4;
                let r = clamp8(i32::from(self.rgb[o]) + off);
                let g = clamp8(i32::from(self.rgb[o + 1]) + off);
                let b = clamp8(i32::from(self.rgb[o + 2]) + off);
                let code = self.flut[((r >> 5) << 6 | (g >> 5) << 3 | (b >> 5)) as usize];
                if self.scr == 6 {
                    self.img[dst + (x >> 2)] |= code << (6 - 2 * (x & 3));
                } else if x & 1 != 0 {
                    self.img[dst + (x >> 1)] |= code;
                } else {
                    self.img[dst + (x >> 1)] = code << 4;
                }
            }
        }
    }

    /// SCREEN 12: Y 에 순서 디더, J·K 는 4점 평균
    fn fast_quant_yjk(&mut self) {
        let (w, h) = (self.w as usize, self.h as usize);
        let amp = 33 * self.dither / 100;
        self.img.fill(0);
        for y in 0..h {
            let dst = y * self.stride as usize;
            let mut x0 = 0;
            while x0 < w {
                let (mut yq, mut sj, mut sk) = ([0i32; 4], 0i32, 0i32);
                for i in 0..4 {
                    let x = x0 + i;
                    let o = (y * w + x) * 3;
                    let (r, g, b) = (i32::from(self.rgb[o]), i32::from(self.rgb[o + 1]), i32::from(self.rgb[o + 2]));
                    let yn = 4 * b + 2 * r + g + (((i32::from(BAYER4[y & 3][x & 3]) * 2 - 15) * amp) >> 4);
                    let y5 = ((yn * 31 + 1020) / 2040).clamp(0, 31);
                    yq[i] = y5;
                    sj += fq(r, 31) - y5;
                    sk += fq(g, 31) - y5;
                }
                let j = ((sj + if sj >= 0 { 2 } else { -2 }) / 4).clamp(-32, 31) & 63;
                let k = ((sk + if sk >= 0 { 2 } else { -2 }) / 4).clamp(-32, 31) & 63;
                self.img[dst + x0] = (yq[0] << 3 | (k & 7)) as u8;
                self.img[dst + x0 + 1] = (yq[1] << 3 | (k >> 3)) as u8;
                self.img[dst + x0 + 2] = (yq[2] << 3 | (j & 7)) as u8;
                self.img[dst + x0 + 3] = (yq[3] << 3 | (j >> 3)) as u8;
                x0 += 4;
            }
        }
    }

    /// 빠른 `make_pic`: 팔레트는 8프레임에 한 번만 갱신(히스토그램도 1/4 만 셈) + 3비트 RGB 조회표
    fn fast_make_pic(&mut self) {
        self.pal_changed = false;
        if self.scr == 12 {
            self.fast_quant_yjk();
            return;
        }
        if self.scr == 8 {
            self.fast_quant8();
            return;
        }
        let n = self.npal as usize;
        let first = !self.pal_valid;
        if first {
            self.fast_n = 0;
        }
        if !first {
            self.fast_n = self.fast_n.wrapping_add(1); // (C 는 `first ||` 로 단락해 첫 장에서는 세지 않음)
        }
        if first || self.fast_n & 7 == 0 {
            self.hist.fill(0);
            let (w, h) = (self.w as usize, self.h as usize);
            let sx = if w > 256 { 4 } else { 2 };
            for y in (0..h).step_by(2) {
                for x in (0..w).step_by(sx) {
                    let o = (y * w + x) * 3;
                    let (r, g, b) = (usize::from(self.rgb[o]), usize::from(self.rgb[o + 1]), usize::from(self.rgb[o + 2]));
                    self.hist[((r * 7 + 127) / 255) << 6 | ((g * 7 + 127) / 255) << 3 | ((b * 7 + 127) / 255)] += 1;
                }
            }
            let mut np = [[0u8; 3]; 16];
            self.make_palette(&mut np, n);
            if first {
                self.pal = np;
                self.pal_valid = true;
                self.pal_changed = true;
            } else {
                let (eo, en) = (self.pal_error(&self.pal, n), self.pal_error(&np, n));
                if en * 100 < eo * 85 {
                    self.pal = np;
                    self.pal_changed = true;
                }
            }
            if self.pal_changed {
                self.nn_lut.fill(0xFF);
                for c in 0..512i32 {
                    self.flut[c as usize] = self.nn_find(((c >> 6) << 5) | 16, (((c >> 3) & 7) << 5) | 16, ((c & 7) << 5) | 16) as u8;
                }
            }
        }
        self.fast_quant_pal();
    }
}

/// 순서 디더 4×4 (Bayer)
const BAYER4: [[u8; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];

/// 8비트 → `n` 단계(반올림): `(v*n+127)/255`
fn fq(v: i32, n: i32) -> i32 {
    (v * n + 127) / 255
}

impl Default for Conv {
    fn default() -> Self {
        Self::new()
    }
}


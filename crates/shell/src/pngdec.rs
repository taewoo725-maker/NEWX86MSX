// made in Kim.T.W. 수정일 : 2026-12-27
//! 아이콘·배지용 PNG 해독 — 9.0.23 `kernel/png.c`(`png_load`·`png_rgba`·`png_has_alpha`)와 `fe.c` 의 `load_png_rgba` 를 그대로.
//!
//! 지원 범위도 C 와 같다:
//! - 색 형식 0 흑백 · 2 RGB · 3 팔레트 · 4 흑백+투명도 · 6 RGBA, 깊이 1~16비트(16비트는 위 바이트, 8비트 미만 흑백·RGB 는 0~255 로 늘림, 팔레트 번호는 그대로).
//! - **인터레이스는 안 됨**(실패), 그림 크기는 부르는 쪽 한도(아이콘·배지 512×128).
//! - `tRNS` 는 팔레트(형식 3)에만 쓰고, 형식 0·2 의 `tRNS`(한 색 투명)는 무시 — 그때 투명도는 없음(C 와 같음).
//! - 덩이 CRC 는 보지 않음, zlib 머리·Adler-32 는 검사(C `tinf_zlib_uncompress`). 압축 풀기는 `msx_core::gunzip::inflate`(같은 tinf 이식).
//! - 필터 0~4, 그 밖 번호는 그 줄을 그대로 둠.
//!
//! C 에서 정의되지 않은 동작(덩이 길이가 파일보다 커서 u32 가 넘치는 경우, 깊이 0 의 0 나눗셈)은 여기서는 실패·0 으로 막는다.

/// 9.0.23 `png.c` 의 작업 자리 크기 (`idat[131072]`, `raw[MAXH * (MAXW * 4 + 1)]`)
pub const IDAT_MAX: usize = 131_072;
/// 줄 자료 자리 (512 × 128 RGBA 8비트 + 줄마다 필터 바이트)
pub const RAW_MAX: usize = 128 * (512 * 4 + 1);
/// 9.0.23 `png_load` 의 최대 크기
pub const MAXW: u32 = 512;
pub const MAXH: u32 = 128;
/// 9.0.23 `load_png_rgba` 가 읽는 파일 최대 (`buf[131072]`)
pub const FILE_MAX: usize = 131_072;

/// 해독한 그림 (줄 자료는 부르는 쪽 버퍼를 빌림)
pub struct Png<'a> {
    pub w: u32,
    pub h: u32,
    depth: u32,
    ctype: u8,
    ch: u32,
    stride: u32,
    has_alpha: bool,
    raw: &'a [u8],
    pal: [[u8; 3]; 256],
    palpha: [u8; 256],
}

fn be32(p: &[u8]) -> u32 {
    (u32::from(p[0]) << 24) | (u32::from(p[1]) << 16) | (u32::from(p[2]) << 8) | u32::from(p[3])
}

fn paeth(a: i32, b: i32, c: i32) -> i32 {
    let p = a + b - c;
    let (pa, pb, pc) = ((p - a).abs(), (p - b).abs(), (p - c).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Adler-32 (9.0.23 `tinf_adler32`)
fn adler32(d: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in d.chunks(5552) {
        for &x in chunk {
            a += u32::from(x);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// zlib 줄기 풀기 (9.0.23 `tinf_zlib_uncompress`): 머리 검사 → deflate → Adler-32 검사. 풀린 길이
pub(crate) fn zlib_uncompress(dst: &mut [u8], src: &[u8]) -> Option<usize> {
    if src.len() < 6 {
        return None;
    }
    let (cmf, flg) = (src[0], src[1]);
    if (256 * u32::from(cmf) + u32::from(flg)) % 31 != 0
        || cmf & 0x0F != 8
        || cmf >> 4 > 7
        || flg & 0x20 != 0
    {
        return None;
    }
    let a32 = be32(&src[src.len() - 4..]);
    let n = msx_core::gunzip::inflate(dst, &src[2..src.len() - 4]).ok()?;
    (a32 == adler32(&dst[..n])).then_some(n)
}

/// 9.0.23 `png_load_core`: `png` 를 풀어 `raw` 에 줄 자료(필터 복원까지)를 둔다. `idat` 는 압축 자료 모으는 자리.
/// 크기가 `maxw`×`maxh` 를 넘거나, 인터레이스·깨진 파일이면 `None`.
pub fn decode<'a>(
    png: &[u8],
    idat: &mut [u8],
    raw: &'a mut [u8],
    maxw: u32,
    maxh: u32,
) -> Option<Png<'a>> {
    const SIG: [u8; 8] = [0x89, b'P', b'N', b'G', 13, 10, 26, 10];
    let len = png.len();
    if len < 33 || png[..8] != SIG {
        return None;
    }
    let (mut w, mut h, mut pos, mut ilen) = (0u32, 0u32, 8usize, 0usize);
    let (mut depth, mut ctype, mut has_trns) = (0u32, 0u8, false);
    let mut pal = [[0u8; 3]; 256];
    let mut palpha = [255u8; 256];
    while pos + 12 <= len {
        let n = be32(&png[pos..]) as usize;
        if pos + 12 + n > len {
            return None;
        }
        let t = &png[pos + 4..pos + 8];
        let d = &png[pos + 8..pos + 8 + n];
        match t {
            b"IHDR" => {
                // C 는 덩이 길이를 보지 않고 13 바이트를 읽음 — 파일 안이면 같게, 밖이면 실패
                let hd = png.get(pos + 8..pos + 8 + 13)?;
                w = be32(hd);
                h = be32(&hd[4..]);
                depth = u32::from(hd[8]);
                ctype = hd[9];
                if hd[12] != 0 || w == 0 || h == 0 || w > maxw || h > maxh {
                    return None; // 인터레이스·큰 그림 안 됨
                }
            }
            b"PLTE" => {
                for (i, p) in pal.iter_mut().enumerate().take((n / 3).min(256)) {
                    p.copy_from_slice(&d[i * 3..i * 3 + 3]);
                }
            }
            b"tRNS" => {
                has_trns = true;
                if ctype == 3 {
                    palpha[..n.min(256)].copy_from_slice(&d[..n.min(256)]);
                }
            }
            b"IDAT" => {
                if ilen + n > idat.len() {
                    return None;
                }
                idat[ilen..ilen + n].copy_from_slice(d);
                ilen += n;
            }
            b"IEND" => break,
            _ => {}
        }
        pos += 12 + n;
    }
    let ch: u32 = match ctype {
        0 => 1,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => 0,
    };
    if w == 0 || ch == 0 || ilen == 0 {
        return None;
    }
    let bpp_bits = ch * depth;
    let bpp = bpp_bits.div_ceil(8) as usize;
    let stride = (u64::from(w) * u64::from(bpp_bits)).div_ceil(8);
    let rlen = u64::from(h) * (stride + 1);
    if rlen > raw.len() as u64 {
        return None;
    }
    let (stride, rlen) = (stride as usize, rlen as usize);
    let got = zlib_uncompress(&mut raw[..rlen], &idat[..ilen])?;
    if got < rlen {
        return None;
    }
    // 줄마다 필터 복원 (제자리)
    for y in 0..h as usize {
        let (before, rest) = raw.split_at_mut(y * (stride + 1));
        let prev: Option<&[u8]> = if y > 0 {
            Some(&before[(y - 1) * (stride + 1) + 1..y * (stride + 1)])
        } else {
            None
        };
        let f = rest[0];
        let cur = &mut rest[1..stride + 1];
        for x in 0..stride {
            let a = if x >= bpp { i32::from(cur[x - bpp]) } else { 0 };
            let b = prev.map_or(0, |p| i32::from(p[x]));
            let c = match prev {
                Some(p) if x >= bpp => i32::from(p[x - bpp]),
                _ => 0,
            };
            let v = i32::from(cur[x]);
            cur[x] = match f {
                1 => v + a,
                2 => v + b,
                3 => v + ((a + b) >> 1),
                4 => v + paeth(a, b, c),
                _ => v,
            } as u8;
        }
    }
    let has_alpha = ctype == 4 || ctype == 6 || (ctype == 3 && has_trns);
    Some(Png {
        w,
        h,
        depth,
        ctype,
        ch,
        stride: stride as u32,
        has_alpha,
        raw: &raw[..rlen],
        pal,
        palpha,
    })
}

impl Png<'_> {
    /// 투명도가 있는 그림인가 (9.0.23 `png_has_alpha`)
    pub fn has_alpha(&self) -> bool {
        self.has_alpha
    }

    /// 8비트 RGBA 그림의 `y` 번째 줄 (한 점에 4바이트). 다른 꼴의 그림이거나 줄이 없으면 `None` — 큰 그림을 빨리 옮길 때 쓴다.
    pub fn row8(&self, y: u32) -> Option<&[u8]> {
        if self.depth != 8 || self.ch != 4 || self.ctype == 3 || y >= self.h {
            return None;
        }
        let a = y as usize * (self.stride as usize + 1) + 1;
        self.raw.get(a..a + self.w as usize * 4)
    }

    /// (x, y) 점의 RGBA 0~255 (9.0.23 `png_rgba`)
    pub fn rgba(&self, x: u32, y: u32) -> [i32; 4] {
        let row = (y * (self.stride + 1) + 1) as usize;
        let mut v = [0i32, 0, 0, 255];
        for (k, vk) in v.iter_mut().enumerate().take(self.ch as usize) {
            let bit = (x * self.ch + k as u32) * self.depth;
            let byte = i32::from(self.raw.get(row + (bit / 8) as usize).copied().unwrap_or(0));
            *vk = if self.depth >= 8 {
                byte
            } else {
                let mask = (1i32 << self.depth) - 1;
                let s = (byte >> (8i32 - self.depth as i32 - (bit % 8) as i32).max(0)) & mask;
                if self.ctype != 3 {
                    s * 255 / mask.max(1)
                } else {
                    s
                }
            };
        }
        if self.ctype == 3 {
            let i = (v[0] & 255) as usize;
            let p = self.pal[i];
            [
                i32::from(p[0]),
                i32::from(p[1]),
                i32::from(p[2]),
                i32::from(self.palpha[i]),
            ]
        } else if self.ch <= 2 {
            [v[0], v[0], v[0], if self.ch == 2 { v[1] } else { 255 }]
        } else {
            [v[0], v[1], v[2], if self.ch == 4 { v[3] } else { 255 }]
        }
    }
}

/// 9.0.23 `load_png_rgba`(파일을 읽은 뒤 부분): PNG 파일 `file` 을 RGBA 로 `out`(`maxw`×`maxh`×4 이상)에 푼다.
/// 돌려주는 값 = (폭, 높이, 흑백 "모양" 그림인가). 흑백 판정: 불투명(α ≥ 32)한 점이 모두 무채색(최대−최소 ≤ 24)이고 어두우면(최대 ≤ 150) 모양.
/// 투명도가 없는 흑백 그림은 어두운 점이 그림이 되도록 α = 255 − R 로 바꾼다. 작업 자리 `idat`·`raw` 는 [`IDAT_MAX`]·[`RAW_MAX`] 이상.
pub fn load_rgba(
    file: &[u8],
    out: &mut [u8],
    maxw: u32,
    maxh: u32,
    idat: &mut [u8],
    raw: &mut [u8],
) -> Option<(u32, u32, bool)> {
    if file.is_empty() || file.len() > FILE_MAX {
        return None;
    }
    let p = decode(file, idat, raw, MAXW, MAXH)?;
    let (w, h) = (p.w, p.h);
    if w > maxw || h > maxh || w == 0 || h == 0 || out.len() < (w * h * 4) as usize {
        return None;
    }
    let alpha = p.has_alpha();
    let mut m = true;
    for y in 0..h {
        for x in 0..w {
            let mut c = p.rgba(x, y);
            if !alpha {
                c[3] = 255;
            }
            let d = ((y * w + x) * 4) as usize;
            for k in 0..4 {
                out[d + k] = c[k] as u8;
            }
            if c[3] >= 32 {
                let mx = c[0].max(c[1]).max(c[2]);
                let mn = c[0].min(c[1]).min(c[2]);
                if mx - mn > 24 || mx > 150 {
                    m = false;
                }
            }
        }
    }
    if !alpha && m {
        for i in 0..(w * h) as usize {
            out[i * 4 + 3] = 255 - out[i * 4];
        }
    }
    Some((w, h, m))
}

/// [`load_rgba`] 와 같되 큰 그림용: 파일 크기·폭·높이 한도를 부르는 쪽이 준 자리(`idat`·`raw`·`out`·`maxw`·`maxh`)로만 정한다 (키보드 그림 964×358 · 시스템 보기 그림).
/// `raw` 는 높이 × (폭 × 4 + 1) 바이트 이상, `idat` 는 압축 자료 크기 이상이어야 한다.
pub fn load_rgba_big(
    file: &[u8],
    out: &mut [u8],
    maxw: u32,
    maxh: u32,
    idat: &mut [u8],
    raw: &mut [u8],
) -> Option<(u32, u32, bool)> {
    if file.is_empty() {
        return None;
    }
    let p = decode(file, idat, raw, maxw, maxh)?;
    let (w, h) = (p.w, p.h);
    if w == 0 || h == 0 || out.len() < (w * h * 4) as usize {
        return None;
    }
    let alpha = p.has_alpha();
    for y in 0..h {
        for x in 0..w {
            let mut c = p.rgba(x, y);
            if !alpha {
                c[3] = 255;
            }
            let d = ((y * w + x) * 4) as usize;
            for k in 0..4 {
                out[d + k] = c[k] as u8;
            }
        }
    }
    Some((w, h, false))
}


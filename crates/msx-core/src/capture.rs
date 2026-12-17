// made in Kim.T.W. 수정일 : 2026-12-13
//! 스크린샷(PNG)·소리 저장(WAV) 만들기 (U-9) — 9.0.23 `kernel/fe_state.inc` 의 `shot_line_raw`·`shot_line`·`zlib_fixed`·`do_screenshot`·`rec_stop` 이식.
//!
//! 파일 이름·폴더(`Screenshots\X86MSX_0001.png`, `Audio\X86MSX_0001.wav`)와 PNG·WAV **바이트까지 9.0.23 과 같다**
//! (PNG = RGB 8비트 필터 0 · zlib 고정 허프만 · LZ77 은 거리 3 과 한 줄 위만 찾음). 순수 계산 — 파일에 쓰는 일은 껍데기(`shell::capture`)가 한다.
//! 할당이 없으므로 출력 자리는 부른 쪽이 준다.

use crate::vdp::{VDP_W, Vdp, yjk_line};

/// 한 줄 = 필터 바이트 1 + RGB 3 바이트 × 점
pub const fn row_bytes(w: usize) -> usize {
    w * 3 + 1
}

/// CRC-32 (PNG 덩이 검사). `c` 는 이어서 계산할 때 앞의 결과(처음 0)
pub fn crc32(c: u32, p: &[u8]) -> u32 {
    let mut c = !c;
    for &b in p {
        let mut k = (c ^ u32::from(b)) & 255;
        for _ in 0..8 {
            k = if k & 1 != 0 { 0xEDB8_8320 ^ (k >> 1) } else { k >> 1 };
        }
        c = k ^ (c >> 8);
    }
    !c
}

// ---------------- MSX 화면 한 줄 → RGB ----------------

/// 9.0.23 `shot_line_raw`: MSX 화면 한 줄(512 점)을 RGB 로. `odd` = 인터레이스 홀수 필드. (모니터 색 흉내는 아직 없음 — 9.0.23 `monitor_tint` 가 기본 모니터면 그대로)
fn shot_line_raw(v: &Vdp<'_>, y: usize, odd: bool, out: &mut [u8]) {
    let s0 = if odd { v.line_odd(y) } else { v.line(y) };
    let dr = if odd { v.line_direct_odd[y] } else { v.line_direct[y] };
    if dr >= 2 {
        let raw: [u8; 256] = core::array::from_fn(|x| s0[2 * x]);
        let mut rgb = [[0u8; 3]; 256];
        let mut pi = [0u8; 256];
        yjk_line(&raw, dr == 3, &mut rgb, &mut pi);
        let ov = v.spr_line(y);
        for x in 0..VDP_W {
            let sx = x >> 1;
            let c = if ov[sx] != 0xFF {
                v.g7_rgb(ov[sx])
            } else if pi[sx] != 0xFF {
                v.palette[usize::from(pi[sx] & 15)]
            } else {
                rgb[sx]
            };
            out[x * 3..x * 3 + 3].copy_from_slice(&c);
        }
        return;
    }
    let lp = usize::from(v.line_pal[y]);
    for x in 0..VDP_W {
        let c = s0[x];
        let rgb = if dr != 0 {
            v.g7_rgb(c)
        } else if v.pal_nsnap > 1 {
            // 4.0.31: 줄마다 팔레트
            v.pal_snap[lp][usize::from(c & 15)]
        } else {
            v.palette[usize::from(c & 15)]
        };
        out[x * 3..x * 3 + 3].copy_from_slice(&rgb);
    }
}

/// 9.0.23 `shot_line`: 위 + 화면 위치 조정(R#18 가로)을 줄마다 적용 — 화면에 보이는 대로
pub fn shot_line(v: &Vdp<'_>, y: usize, odd: bool, out: &mut [u8]) {
    shot_line_raw(v, y, odd, out);
    if !v.v9938 {
        return;
    }
    let adj = i32::from((v.line_adj[y] & 15) ^ 7) - 7;
    if adj == 0 {
        return;
    }
    let mut sh = adj * 2;
    let n = VDP_W;
    let bd = v.palette[usize::from(v.line_bd[y] & 15)];
    if sh > 0 {
        let sh = sh as usize;
        out.copy_within(0..(n - sh) * 3, sh * 3);
        for x in 0..sh {
            out[x * 3..x * 3 + 3].copy_from_slice(&bd);
        }
    } else {
        sh = -sh;
        let sh = sh as usize;
        out.copy_within(sh * 3..n * 3, 0);
        for x in n - sh..n {
            out[x * 3..x * 3 + 3].copy_from_slice(&bd);
        }
    }
}

/// 9.0.23 `do_screenshot`(MSX 화면만): 512 × (줄 × 2) 을 `raw` 에 원시 줄로. 자리가 모자라면 `None`. 돌려줌 = (폭, 높이)
pub fn vdp_raw(v: &Vdp<'_>, disp_lines: u32, raw: &mut [u8]) -> Option<(u32, u32)> {
    let lines = if disp_lines == 0 { 192 } else { disp_lines };
    let (w, h) = (VDP_W, lines as usize * 2);
    let row = row_bytes(w);
    if raw.len() < row * h {
        return None;
    }
    for (y, o) in raw.chunks_exact_mut(row).take(h).enumerate() {
        let ly = y / 2;
        o[0] = 0;
        shot_line(v, ly, y & 1 != 0 && v.line_eo[ly] != 0, &mut o[1..]);
    }
    Some((w as u32, h as u32))
}

/// 9.0.23 `do_screenshot_ui`(보이는 화면 그대로): 프레임 버퍼 `fb`(한 점 = u32, 한 줄 `pitch` 점) `w × h` 를 `N` 분의 1 로 줄여(14 MiB 를 넘지 않을 때까지)
/// `raw` 에 원시 줄로 쓴다. `bgr` = 점이 `0x00RRGGBB`(껍데기 `Screen::bgr`). 돌려줌 = (폭, 높이).
pub fn fb_raw(fb: &[u32], w: u32, h: u32, pitch: u32, bgr: bool, raw: &mut [u8]) -> Option<(u32, u32)> {
    if w == 0 || h == 0 {
        return None;
    }
    let mut n = 1u32;
    while (w / n) * (h / n) * 3 + h / n > (14 << 20) {
        n += 1;
    }
    let (ow, oh) = (w / n, h / n);
    let row = row_bytes(ow as usize);
    if ow == 0 || oh == 0 || raw.len() < row * oh as usize || fb.len() < (pitch as usize) * (h as usize - 1) + w as usize {
        return None;
    }
    for y in 0..oh as usize {
        let o = &mut raw[y * row..(y + 1) * row];
        o[0] = 0;
        let src = &fb[y * n as usize * pitch as usize..];
        for x in 0..ow as usize {
            let p = src[x * n as usize];
            let (r, g, b) = if bgr { ((p >> 16) as u8, (p >> 8) as u8, p as u8) } else { (p as u8, (p >> 8) as u8, (p >> 16) as u8) };
            o[1 + x * 3] = r;
            o[2 + x * 3] = g;
            o[3 + x * 3] = b;
        }
    }
    Some((ow, oh))
}

// ---------------- PNG ----------------

struct ZBits<'a> {
    o: &'a mut [u8],
    n: usize,
    bits: u32,
    nb: u32,
    err: bool,
}

impl ZBits<'_> {
    /// 아래 비트부터
    fn put(&mut self, v: u32, n: u32) {
        self.bits |= v << self.nb;
        self.nb += n;
        while self.nb >= 8 {
            if self.n < self.o.len() {
                self.o[self.n] = self.bits as u8;
                self.n += 1;
            } else {
                self.err = true;
            }
            self.bits >>= 8;
            self.nb -= 8;
        }
    }
    /// 허프만 부호는 위 비트부터
    fn huff(&mut self, code: u32, len: u32) {
        let mut r = 0u32;
        for i in 0..len {
            r |= ((code >> i) & 1) << (len - 1 - i);
        }
        self.put(r, len);
    }
    fn lit(&mut self, v: u32) {
        if v < 144 {
            self.huff(0x30 + v, 8);
        } else if v < 256 {
            self.huff(0x190 + (v - 144), 9);
        } else if v < 280 {
            self.huff(v - 256, 7);
        } else {
            self.huff(0xC0 + (v - 280), 8);
        }
    }
    fn matched(&mut self, len: u32, dist: u32) {
        const LB: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
        const LE: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
        const DB: [u32; 30] = [
            1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
        ];
        let mut li = 28usize;
        while u32::from(LB[li]) > len {
            li -= 1;
        }
        self.lit(257 + li as u32);
        if LE[li] != 0 {
            self.put(len - u32::from(LB[li]), u32::from(LE[li]));
        }
        let mut di = 29usize;
        while DB[di] > dist {
            di -= 1;
        }
        self.huff(di as u32, 5);
        let de = if di < 4 { 0 } else { di as u32 / 2 - 1 };
        if de != 0 {
            self.put(dist - DB[di], de);
        }
    }
}

/// 9.0.23 `do_screenshot` 의 PNG 조립(`zlib_fixed` 포함)을 **조각내어** 하는 압축기 — 주 코어가 프레임마다 조금씩 해서 MSX·소리가 안 선다.
/// 어떻게 나눠 불러도 나오는 바이트는 같다. `raw` 와 `out` 은 부를 때마다 같은 것을 준다.
#[derive(Clone, Copy, Debug)]
pub struct PngEnc {
    row: usize,
    /// 압축할 원시 바이트 수
    len: usize,
    /// 압축을 마친 원시 바이트 수
    i: usize,
    /// zlib 스트림에 쓴 바이트 수와 아직 못 채운 비트
    n: usize,
    bits: u32,
    nb: u32,
    a1: u32,
    a2: u32,
    crc: u32,
}

/// [`PngEnc::step`] 의 결과
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PngStep {
    More,
    /// 다 됨: PNG 바이트 수
    Done(usize),
    /// `out` 자리 모자람
    Full,
}

/// IDAT 덩이가 시작하는 곳 (머리 8 + IHDR 25)
const IDAT: usize = 33;

impl PngEnc {
    /// 머리를 써 두고 시작. `raw` = 줄마다 필터 바이트 0 + RGB, `w × h`. 자리가 모자라면 `None`
    pub fn new(raw: &[u8], w: u32, h: u32, out: &mut [u8]) -> Option<Self> {
        let row = row_bytes(w as usize);
        if raw.len() < row * h as usize || out.len() < 8 + 25 + 8 + 12 + 12 {
            return None;
        }
        out[..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 13, 10, 26, 10]);
        let n = 8usize;
        out[n..n + 4].copy_from_slice(&13u32.to_be_bytes());
        out[n + 4..n + 8].copy_from_slice(b"IHDR");
        out[n + 8..n + 12].copy_from_slice(&w.to_be_bytes());
        out[n + 12..n + 16].copy_from_slice(&h.to_be_bytes());
        out[n + 16..n + 21].copy_from_slice(&[8, 2, 0, 0, 0]);
        let c = crc32(0, &out[n + 4..n + 21]);
        out[n + 21..n + 25].copy_from_slice(&c.to_be_bytes());
        out[IDAT + 4..IDAT + 8].copy_from_slice(b"IDAT");
        let mut e = Self { row, len: row * h as usize, i: 0, n: 0, bits: 0, nb: 0, a1: 1, a2: 0, crc: crc32(0, b"IDAT") };
        let room = out.len().checked_sub(IDAT + 8 + 4 + 12)?;
        let mut z = ZBits { o: &mut out[IDAT + 8..IDAT + 8 + room], n: 0, bits: 0, nb: 0, err: false };
        z.put(0x78, 8);
        z.put(0x01, 8);
        z.put(1, 1);
        z.put(1, 2); // 마지막 블록, 고정 허프만
        if z.err {
            return None;
        }
        (e.n, e.bits, e.nb) = (z.n, z.bits, z.nb);
        e.crc = crc32(e.crc, &out[IDAT + 8..IDAT + 8 + e.n]);
        Some(e)
    }

    /// 원시 바이트를 `chunk` 만큼(조금 넘을 수 있음) 더 압축한다. 마지막이면 꼬리까지 쓰고 [`PngStep::Done`]
    pub fn step(&mut self, raw: &[u8], out: &mut [u8], chunk: usize) -> PngStep {
        let len = self.len;
        let Some(room) = out.len().checked_sub(IDAT + 8 + 4 + 12) else {
            return PngStep::Full;
        };
        let (from, wrote) = (self.i, self.n);
        let stop = from.saturating_add(chunk.max(1)).min(len);
        let mut z = ZBits { o: &mut out[IDAT + 8..IDAT + 8 + room], n: self.n, bits: self.bits, nb: self.nb, err: false };
        let mut i = from;
        while i < stop {
            let (mut best, mut bd) = (0usize, 0usize);
            for d in [3usize, self.row] {
                if d > i || d > 32768 {
                    continue;
                }
                let lim = (len - i).min(258);
                let mut m = 0usize;
                while m < lim && raw[i + m] == raw[i + m - d] {
                    m += 1;
                }
                if m > best {
                    best = m;
                    bd = d;
                }
            }
            if best >= 3 {
                z.matched(best as u32, bd as u32);
                i += best;
            } else {
                z.lit(u32::from(raw[i]));
                i += 1;
            }
            if z.err {
                return PngStep::Full;
            }
        }
        // adler32: 5552 바이트까지는 나머지를 미뤄도 넘치지 않는다
        for part in raw[from..i].chunks(5552) {
            for &b in part {
                self.a1 += u32::from(b);
                self.a2 += self.a1;
            }
            self.a1 %= 65521;
            self.a2 %= 65521;
        }
        let end = i >= len;
        if end {
            z.lit(256);
            if z.nb != 0 {
                z.put(0, 8 - z.nb);
            }
            let ad = (self.a2 << 16) | self.a1;
            z.put(ad >> 24, 8);
            z.put((ad >> 16) & 255, 8);
            z.put((ad >> 8) & 255, 8);
            z.put(ad & 255, 8);
        }
        if z.err {
            return PngStep::Full;
        }
        (self.i, self.n, self.bits, self.nb) = (i, z.n, z.bits, z.nb);
        self.crc = crc32(self.crc, &out[IDAT + 8 + wrote..IDAT + 8 + self.n]);
        if !end {
            return PngStep::More;
        }
        let zl = self.n;
        out[IDAT..IDAT + 4].copy_from_slice(&(zl as u32).to_be_bytes());
        let mut n = IDAT + 8 + zl;
        out[n..n + 4].copy_from_slice(&self.crc.to_be_bytes());
        n += 4;
        out[n..n + 4].copy_from_slice(&0u32.to_be_bytes());
        out[n + 4..n + 8].copy_from_slice(b"IEND");
        let c = crc32(0, b"IEND");
        out[n + 8..n + 12].copy_from_slice(&c.to_be_bytes());
        PngStep::Done(n + 12)
    }
}

/// PNG 한 장이 최대 차지할 바이트 수 (고정 허프만 최악 = 원시 × 9/8 + 머리·꼬리)
pub const fn png_max(raw_len: usize) -> usize {
    raw_len + raw_len / 8 + 128
}

/// 한 번에 다 만들기 ([`PngEnc`]). 돌려줌 = 바이트 수, `None` = 자리 모자람.
pub fn png_encode(raw: &[u8], w: u32, h: u32, out: &mut [u8]) -> Option<usize> {
    match PngEnc::new(raw, w, h, out)?.step(raw, out, usize::MAX) {
        PngStep::Done(n) => Some(n),
        _ => None,
    }
}

// ---------------- WAV ----------------

/// 9.0.23 `rec_stop` 의 WAV 머리 44 바이트 (48 kHz 16 비트, 스테레오면 2 채널). `data` = 소리 바이트 수
pub fn wav_header(stereo: bool, data: u32) -> [u8; 44] {
    let mut h: [u8; 44] = [
        b'R', b'I', b'F', b'F', 0, 0, 0, 0, b'W', b'A', b'V', b'E', b'f', b'm', b't', b' ', 16, 0, 0, 0, 1, 0, 1, 0, 0x80, 0xBB, 0, 0, 0, 0x77, 1, 0, 2, 0, 16, 0, b'd', b'a', b't', b'a', 0, 0, 0, 0,
    ];
    if stereo {
        h[22] = 2;
        h[28] = 0x00;
        h[29] = 0xEE;
        h[30] = 0x02;
        h[31] = 0;
        h[32] = 4; // 채널 2, 초당 192000 바이트, 블록 4
    }
    h[4..8].copy_from_slice(&(data + 36).to_le_bytes());
    h[40..44].copy_from_slice(&data.to_le_bytes());
    h
}

/// 소리 저장 쪽 표본 쌓기 (9.0.23 `rec_feed`): 한 프레임 소리를 모아 둔다. 자리 = `buf`(헤더 44 바이트 뒤부터 표본).
pub struct WavRec {
    pub stereo: bool,
    /// 지금까지 쌓은 표본 수 (스테레오는 좌우 한 쌍이 하나)
    pub n: usize,
}

impl WavRec {
    /// 표본 자리(`buf` 는 44 바이트 머리 + 표본)로 더 쌓을 수 있는 표본 수 한도
    pub fn max(&self, buf_len: usize) -> usize {
        buf_len.saturating_sub(44) / if self.stereo { 4 } else { 2 }
    }

    /// 모노 `s` 또는 스테레오 (`l`,`r`) 를 덧붙인다. 가득 차면 `true` (9.0.23: 가득 참 → 저장하고 끝)
    pub fn feed(&mut self, buf: &mut [u8], s: &[i16], l: &[i16], r: &[i16]) -> bool {
        let max = self.max(buf.len());
        let cnt = if self.stereo { l.len().min(r.len()) } else { s.len() };
        let room = max - self.n;
        let cnt = cnt.min(room);
        for i in 0..cnt {
            if self.stereo {
                let o = 44 + (self.n + i) * 4;
                buf[o..o + 2].copy_from_slice(&l[i].to_le_bytes());
                buf[o + 2..o + 4].copy_from_slice(&r[i].to_le_bytes());
            } else {
                let o = 44 + (self.n + i) * 2;
                buf[o..o + 2].copy_from_slice(&s[i].to_le_bytes());
            }
        }
        self.n += cnt;
        self.n >= max
    }

    /// 머리를 채우고 파일 전체 길이(44 + 소리)를 돌려준다
    pub fn finish(&self, buf: &mut [u8]) -> usize {
        let data = (self.n * if self.stereo { 4 } else { 2 }) as u32;
        buf[..44].copy_from_slice(&wav_header(self.stereo, data));
        44 + data as usize
    }
}

// ---------------- 파일 이름 ----------------

/// 9.0.23 `next_free_name(dir, "X86MSX_", ext)` 의 `k`(1~9999) 번째 후보 이름: `폴더/X86MSX_0001.ext` (펌웨어·서비스 경로 꼴 `/`).
/// 돌려줌 = 쓴 바이트 수
pub fn numbered_name(dir: &str, ext: &str, k: u32, out: &mut [u8]) -> Option<usize> {
    let mut n = 0usize;
    let mut put = |s: &[u8]| -> Option<()> {
        out.get_mut(n..n + s.len())?.copy_from_slice(s);
        n += s.len();
        Some(())
    };
    put(dir.as_bytes())?;
    put(b"/X86MSX_")?;
    put(&[b'0' + (k / 1000 % 10) as u8, b'0' + (k / 100 % 10) as u8, b'0' + (k / 10 % 10) as u8, b'0' + (k % 10) as u8])?;
    put(ext.as_bytes())?;
    Some(n)
}

/// 스크린샷 폴더·확장자 / 소리 저장 폴더·확장자
pub const SHOT_DIR: &str = "Screenshots";
pub const SHOT_EXT: &str = ".png";
pub const AUDIO_DIR: &str = "Audio";
pub const AUDIO_EXT: &str = ".wav";


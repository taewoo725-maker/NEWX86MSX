// made in Kim.T.W. 수정일 : 2026-12-30
//! AVI(RIFF) 분리기: 머리(hdrl)·색인(idx1)을 읽어 영상(MJPEG·MPEG-4)·소리(PCM·AC3) 조각의 위치 표를 만든다 (9.0.23 `avi.c`·`avi.h`).
//! 색인이 없거나 안 맞으면 movi 를 차례로 훑는다. 해독은 안 한다.

use crate::mp4info::{MP4E_NOMOOV, MP4E_NONE, MP4E_NOVIDEO, MP4E_READ, Mp4Read};

/// 머리에서 읽은 정보 (9.0.23 `AviInfo`)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AviInfo {
    /// 영상 코덱 4글자 (MJPG 등)
    pub vfcc: u32,
    pub w: i32,
    pub h: i32,
    /// 영상 조각 수
    pub nv: u32,
    /// 초당 프레임 = rate / scale
    pub scale: u32,
    pub rate: u32,
    pub has_audio: i32,
    /// WAVEFORMATEX: 형식(1 = PCM), 채널, 비트, 샘플율
    pub atag: i32,
    pub ach: i32,
    pub abits: i32,
    pub arate: u32,
    /// 1초의 소리 바이트 수
    pub abps: u32,
    /// 소리 조각 수
    pub na: u32,
    /// 영상 형식(BITMAPINFOHEADER) 뒤에 붙은 해독기 머리의 위치·길이 (없으면 0)
    pub vex: (u32, u32),
}

/// 호출한 쪽 배열에 채움 (용량은 슬라이스 길이, 넘으면 거기까지). voff/vsize/vkey: 영상, aoff/asize: 소리
pub struct AviTabs<'a> {
    pub voff: &'a mut [u32],
    pub vsize: &'a mut [u32],
    /// 영상 조각마다 키 프레임 비트(조각 번호 / 8 번째 바이트의 비트). 길이 ≥ (영상 용량 + 7) / 8
    pub vkey: &'a mut [u8],
    pub aoff: &'a mut [u32],
    pub asize: &'a mut [u32],
}

fn le32(p: &[u8]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 8 | u32::from(p[2]) << 16 | u32::from(p[3]) << 24
}

fn le16(p: &[u8]) -> u32 {
    u32::from(p[0]) | u32::from(p[1]) << 8
}

const fn fcc(s: &[u8; 4]) -> u32 {
    u32::from_le_bytes(*s)
}

/// MPEG-4 Part 2 (XviD·DivX 4/5 등) 영상인가 — `vfcc` 의 네 글자로 (대소문자 안 가림). DivX 3 은 다른 형식이라 아님
pub fn is_mpeg4(vfcc: u32) -> bool {
    const UP: u32 = 0xDFDF_DFDF;
    [b"XVID", b"DIVX", b"DX50", b"FMP4", b"MP4V", b"XVIX", b"RMP4", b"3IV2", b"3IVX", b"DIV5"].iter().any(|k| fcc(k) & UP == vfcc & UP)
}

/// `RIFF....AVI ` 인가 (9.0.23 `avi_is`)
pub fn is(rd: &mut dyn Mp4Read, size: u32) -> bool {
    let mut h = [0u8; 12];
    if size < 32 || !rd.read(0, &mut h) {
        return false;
    }
    &h[0..4] == b"RIFF" && &h[8..12] == b"AVI "
}

struct Ctx<'a> {
    rd: &'a mut dyn Mp4Read,
    size: u32,
    o: &'a mut AviInfo,
    vstream: i32,
    astream: i32,
    cur: i32,
    usec: u32,
    /// 파일 안의 읽기가 안 됨 (늦게 오는 읽기 포함): 뒤는 읽지 않고 끝에서 [`MP4E_READ`] — 색인을 일부만 읽고 짧은 영상으로 여기지 않게
    fail: bool,
}

impl Ctx<'_> {
    fn rd_(&mut self, off: u32, b: &mut [u8]) -> bool {
        let n = b.len() as u32;
        if self.fail || off > self.size || n > self.size - off {
            return false;
        }
        self.fail = !self.rd.read(off, b);
        !self.fail
    }

    fn parse_strl(&mut self, mut p: u32, end: u32) {
        let mut typ = 0u32;
        let idx = self.cur;
        while p.wrapping_add(8) <= end {
            let mut h = [0u8; 8];
            if !self.rd_(p, &mut h) {
                return;
            }
            let id = le32(&h);
            let mut sz = le32(&h[4..]);
            let body = p + 8;
            if sz > end - body {
                sz = end - body;
            }
            let mut b = [0u8; 48];
            if id == fcc(b"strh") && sz >= 36 && self.rd_(body, &mut b[..36]) {
                typ = le32(&b);
                let handler = le32(&b[4..]);
                let sc = le32(&b[20..]);
                let rt = le32(&b[24..]);
                if typ == fcc(b"vids") && self.vstream < 0 {
                    self.vstream = idx;
                    self.o.vfcc = handler;
                    self.o.scale = sc;
                    self.o.rate = rt;
                } else if typ == fcc(b"auds") && self.astream < 0 {
                    self.astream = idx;
                }
            } else if id == fcc(b"strf") && sz >= 16 && self.rd_(body, &mut b[..(if sz < 48 { sz } else { 48 }) as usize]) {
                if typ == fcc(b"vids") && idx == self.vstream && sz >= 20 {
                    self.o.w = le32(&b[4..]) as i32;
                    self.o.h = le32(&b[8..]) as i32;
                    if self.o.h < 0 {
                        self.o.h = -self.o.h;
                    }
                    let comp = le32(&b[16..]);
                    if comp != 0 {
                        self.o.vfcc = comp; // biCompression 이 있으면 그것이 정확
                    }
                    if sz > 40 {
                        self.o.vex = (body + 40, sz - 40);
                    }
                } else if typ == fcc(b"auds") && idx == self.astream {
                    self.o.has_audio = 1;
                    self.o.atag = le16(&b) as i32;
                    self.o.ach = le16(&b[2..]) as i32;
                    self.o.arate = le32(&b[4..]);
                    self.o.abps = le32(&b[8..]);
                    self.o.abits = if sz >= 16 { le16(&b[14..]) as i32 } else { 0 };
                }
            }
            p = body.wrapping_add(sz).wrapping_add(sz & 1);
        }
    }

    fn parse_hdrl(&mut self, mut p: u32, end: u32, depth: u32) {
        while p.wrapping_add(8) <= end {
            let mut h = [0u8; 12];
            if !self.rd_(p, &mut h) {
                return;
            }
            let id = le32(&h);
            let mut sz = le32(&h[4..]);
            let body = p + 8;
            if sz > end - body {
                sz = end - body;
            }
            if id == fcc(b"avih") && sz >= 40 {
                let mut b = [0u8; 40];
                if self.rd_(body, &mut b) {
                    self.usec = le32(&b);
                    if self.o.w == 0 {
                        self.o.w = le32(&b[32..]) as i32;
                    }
                    if self.o.h == 0 {
                        self.o.h = le32(&b[36..]) as i32;
                    }
                }
            } else if id == fcc(b"LIST") && sz >= 4 {
                if &h[8..12] == b"strl" {
                    self.parse_strl(body + 4, body + sz);
                    self.cur += 1;
                } else {
                    if depth < 8 {
                        self.parse_hdrl(body + 4, body + sz, depth + 1);
                    }
                }
            }
            p = body.wrapping_add(sz).wrapping_add(sz & 1);
        }
    }

    fn is_vid(&self, id: &[u8]) -> bool {
        self.vstream >= 0 && i32::from(id[0]) == i32::from(b'0') + self.vstream / 10 && i32::from(id[1]) == i32::from(b'0') + self.vstream % 10 && id[2] == b'd' && (id[3] == b'b' || id[3] == b'c')
    }

    fn is_aud(&self, id: &[u8]) -> bool {
        self.astream >= 0 && i32::from(id[0]) == i32::from(b'0') + self.astream / 10 && i32::from(id[1]) == i32::from(b'0') + self.astream % 10 && id[2] == b'w' && id[3] == b'b'
    }

    /// MPEG-4 조각이 화면 안 그림(I)으로 시작하는가 — 색인이 없을 때
    fn mpeg4_key(&mut self, body: u32, sz: u32) -> bool {
        let mut b = [0u8; 256];
        let n = sz.min(256) as usize;
        if !self.rd_(body, &mut b[..n]) {
            return false;
        }
        b[..n].windows(5).find(|w| w[..4] == [0, 0, 1, 0xB6]).is_some_and(|w| w[4] >> 6 == 0)
    }

    fn add(&mut self, t: &mut Option<AviTabs<'_>>, vid: bool, dataoff: u32, sz: u32, key: bool) {
        if vid {
            let nv = self.o.nv as usize;
            if let Some(t) = t.as_mut()
                && nv < t.voff.len()
            {
                t.voff[nv] = dataoff;
                t.vsize[nv] = sz;
                if key {
                    t.vkey[nv >> 3] |= 1u8 << (nv & 7);
                }
            }
            self.o.nv += 1;
        } else {
            let na = self.o.na as usize;
            if let Some(t) = t.as_mut()
                && na < t.aoff.len()
            {
                t.aoff[na] = dataoff;
                t.asize[na] = sz;
            }
            self.o.na += 1;
        }
    }
}

/// AVI 를 읽어 `out` 을 채우고, `tabs` 가 있으면 조각 위치 표도 채운다. 성공 [`MP4E_NONE`] (9.0.23 `avi_parse`)
pub fn parse(rd: &mut dyn Mp4Read, size: u32, out: &mut AviInfo, mut tabs: Option<AviTabs<'_>>) -> u8 {
    *out = AviInfo::default();
    let is_avi = is(rd, size);
    let mut c = Ctx { rd, size, o: out, vstream: -1, astream: -1, cur: 0, usec: 0, fail: false };
    if !is_avi {
        return MP4E_READ;
    }
    let mut p = 12u32;
    let (mut movi, mut movi_end, mut idx, mut idx_n, mut hasidx) = (0u32, 0u32, 0u32, 0u32, false);
    let mut g = 0;
    while g < 64 && p.wrapping_add(8) <= size {
        g += 1;
        let mut h = [0u8; 12];
        let want = if 12 > size - p { size - p } else { 12 } as usize;
        if !c.rd_(p, &mut h[..want]) {
            break;
        }
        let id = le32(&h);
        let mut sz = le32(&h[4..]);
        let body = p + 8;
        if sz > size - body {
            sz = size - body;
        }
        if id == fcc(b"LIST") && sz >= 4 {
            if &h[8..12] == b"hdrl" {
                c.parse_hdrl(body + 4, body + sz, 0);
            } else if &h[8..12] == b"movi" {
                movi = body; // movi = 'movi' 4글자 위치
                movi_end = body + sz;
            }
        } else if id == fcc(b"idx1") {
            idx = body;
            idx_n = sz / 16;
            hasidx = true;
        }
        p = body.wrapping_add(sz).wrapping_add(sz & 1);
    }
    if c.fail {
        return MP4E_READ;
    }
    if c.vstream < 0 {
        return MP4E_NOVIDEO;
    }
    if movi == 0 {
        return MP4E_NOMOOV;
    }
    if c.o.w <= 0 || c.o.h <= 0 {
        return MP4E_READ;
    }
    let mut ok = false;
    if hasidx && idx_n != 0 {
        // 색인: 첫 항목으로 오프셋 기준 (movi 시작 기준 / 파일 시작 기준) 정함
        let mut e = [0u8; 16];
        let mut hh = [0u8; 8];
        let mut base = 0u32;
        let mut found = false;
        if c.rd_(idx, &mut e) {
            let o = le32(&e[8..]);
            if c.rd_(movi.wrapping_add(o), &mut hh) && hh[..4] == e[..4] {
                base = movi;
                found = true;
            } else if c.rd_(o, &mut hh) && hh[..4] == e[..4] {
                base = 0;
                found = true;
            }
        }
        if found {
            let mut i = 0u32;
            while i < idx_n {
                let mut b = [0u8; 16 * 128];
                let m = if idx_n - i < 128 { idx_n - i } else { 128 };
                if !c.rd_(idx.wrapping_add(i * 16), &mut b[..(m * 16) as usize]) {
                    break;
                }
                for k in 0..m as usize {
                    let q = &b[k * 16..k * 16 + 16];
                    let fl = le32(&q[4..]);
                    let off = le32(&q[8..]);
                    let sz = le32(&q[12..]);
                    let at = base.wrapping_add(off).wrapping_add(8);
                    if at > size || sz > size - at {
                        continue;
                    }
                    if c.is_vid(q) {
                        c.add(&mut tabs, true, at, sz, fl & 0x10 != 0);
                    } else if c.is_aud(q) {
                        c.add(&mut tabs, false, at, sz, false);
                    }
                }
                i += m;
            }
            ok = c.o.nv > 0;
        }
    }
    if c.fail {
        return MP4E_READ;
    }
    if !ok {
        // 색인이 없거나 안 맞음: movi 를 차례로 훑음
        c.o.nv = 0;
        c.o.na = 0;
        if let Some(t) = tabs.as_mut() {
            let n = t.voff.len().div_ceil(8);
            for v in t.vkey[..n].iter_mut() {
                *v = 0;
            }
        }
        let mut q = movi.wrapping_add(4);
        while q.wrapping_add(8) <= movi_end {
            let mut hh = [0u8; 12];
            if !c.rd_(q, &mut hh[..8]) {
                break;
            }
            if hh[..8] == [0; 8] {
                break; // 뒤가 0 으로 찬 (받다 만) 파일: 8 바이트씩 끝까지 걷지 않음
            }
            let sz = le32(&hh[4..]);
            let body = q + 8;
            if &hh[..4] == b"LIST" {
                q = body + 4; // rec 목록은 안으로
                continue;
            }
            if sz > movi_end - body && sz > size - body {
                break;
            }
            if c.is_vid(&hh) {
                let key = !is_mpeg4(c.o.vfcc) || c.mpeg4_key(body, sz);
                c.add(&mut tabs, true, body, sz, key);
            } else if c.is_aud(&hh) {
                c.add(&mut tabs, false, body, sz, false);
            }
            q = body.wrapping_add(sz).wrapping_add(sz & 1);
            if c.o.nv >= 262_144 {
                break;
            }
        }
        ok = c.o.nv > 0;
    }
    if c.fail {
        return MP4E_READ;
    }
    if !ok {
        return MP4E_NOVIDEO;
    }
    if let Some(t) = tabs.as_mut() {
        if c.o.nv as usize > t.voff.len() {
            c.o.nv = t.voff.len() as u32;
        }
        if c.o.na as usize > t.aoff.len() {
            c.o.na = t.aoff.len() as u32;
        }
        if !t.vkey.is_empty() && t.vkey[0] & 1 == 0 {
            t.vkey[0] |= 1; // 첫 조각은 키
        }
    }
    if c.o.rate == 0 || c.o.scale == 0 {
        c.o.scale = if c.usec != 0 { c.usec } else { 66_667 };
        c.o.rate = 1_000_000;
    }
    MP4E_NONE
}

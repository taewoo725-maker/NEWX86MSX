// made in Kim.T.W. 수정일 : 2026-12-23
//! MP4/M4V/MOV 상자 구조만 읽어 길이·크기·코덱을 알아냄 (9.0.23 `mp4info.c`·`mp4info.h`). 해독은 안 한다.
//! 표(stts·stsz 등)는 통째로 읽지 않고 머리만 읽으므로 몇 GB 파일도 빠르다. 파일은 [`Mp4Read`] 로만 접근한다.
//! 9.0.23 과 같은 결과가 나오도록 C 의 검사·한계(상자 4096 개·깊이 6·잘린 파일 처리)를 그대로 따른다.

use crate::avi;

/// 오류 코드 (OPEN 실패 때 25h 로 1바이트로 읽힘). 0 = 오류 없음
pub const MP4E_NONE: u8 = 0;
/// 파일을 못 읽음 / MP4 가 아님 / 깨짐
pub const MP4E_READ: u8 = 1;
/// 영상 트랙이 없음
pub const MP4E_NOVIDEO: u8 = 2;
/// 지원하지 않는 영상 코덱
pub const MP4E_VCODEC: u8 = 3;
/// 코덱은 맞으나 프로파일·크기가 범위 밖
pub const MP4E_PROFILE: u8 = 4;
/// 구조는 읽었으나 해독기가 아직 없음
pub const MP4E_NODECODER: u8 = 5;
/// 이 SCREEN 값은 MP4 에 못 씀
pub const MP4E_SCREEN: u8 = 6;
/// moov 상자를 못 찾음 (스트리밍용 조각 MP4 등)
pub const MP4E_NOMOOV: u8 = 7;
/// 가로·세로가 한도(1920x1088)를 넘음
pub const MP4E_TOOBIG: u8 = 13;
/// 해독기가 첫 화면을 만들지 못함
pub const MP4E_DECODE: u8 = 14;
/// 영상이 너무 길어 샘플 표를 못 잡음
pub const MP4E_TOOLONG: u8 = 12;

/// 파일 읽기: `off` 에서 `buf.len()` 바이트를 채운다. 성공하면 `true` (9.0.23 `Mp4Read` 가 0 을 돌려주는 것)
pub trait Mp4Read {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool;
    /// 기다리지 않는 읽기: 끝났으면 `Some(성공)`, 아직이면 `None` (받아 두기는 걸어 둠 — 나중에 같은 읽기를 다시). 기본: 기다리는 읽기
    fn read_nb(&mut self, off: u32, buf: &mut [u8]) -> Option<bool> {
        Some(self.read(off, buf))
    }
    /// 시계(ms). 없으면 `None` — 해독 시간 제한(`Player::frame` 의 `budget_ms`)이 꺼진다 (9.0.23 `mmusb_ms`)
    fn now_ms(&mut self) -> Option<u32> {
        None
    }
}

/// 읽은 정보 (9.0.23 `Mp4Info`)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Mp4Info {
    /// 영상 샘플 항목 4글자 ('avc1' 등), 없으면 0
    pub vcodec: u32,
    /// 소리 샘플 항목 4글자 ('mp4a' 등), 없으면 0
    pub acodec: u32,
    pub width: u16,
    pub height: u16,
    /// 영상 샘플 수
    pub nframes: u32,
    /// 영상 길이 (밀리초)
    pub dur_ms: u32,
    /// 평균 초당 프레임 ×100
    pub fps100: u32,
    pub avc_profile: u8,
    pub avc_level: u8,
    /// esds 의 오디오 객체 종류 (2 = AAC-LC), 모르면 0
    pub aac_obj: u8,
    pub channels: u16,
    pub rate: u32,
    pub has_audio: u8,
    /// moof 가 보임
    pub fragmented: u8,
    /// AVI 파일 (vcodec = MJPG)
    pub avi: u8,
    /// MKV 파일 (위치 표 없이 재생하면서 블록을 걸어감, [`crate::mkv`])
    pub mkv: u8,
    /// 진단: 마지막 최상위 상자 4글자, 최상위 상자 수, mvhd 시간 단위, 읽은 상자 수
    pub dbg_last: u32,
    pub dbg_top: u32,
    pub dbg_mvts: u32,
    pub dbg_boxes: u16,
    /// 영상 트랙의 표 위치 (상자 안쪽 = 버전·플래그 시작. 없으면 0)
    pub timescale: u32,
    pub tb_stsz: u32,
    pub tb_stco: u32,
    pub tb_co64: u32,
    pub tb_stsc: u32,
    pub tb_stts: u32,
    pub tb_stss: u32,
    pub tb_avcc: u32,
    pub tb_avcc_len: u32,
    /// 소리 트랙의 표 위치와 AudioSpecificConfig (파일 안 위치·길이)
    pub ta_stsz: u32,
    pub ta_stco: u32,
    pub ta_co64: u32,
    pub ta_stsc: u32,
    pub ta_asc: u32,
    pub ta_asc_len: u32,
    pub a_timescale: u32,
}

const fn fourcc(a: u8, b: u8, c: u8, d: u8) -> u32 {
    (a as u32) << 24 | (b as u32) << 16 | (c as u32) << 8 | d as u32
}

const MOOV: u32 = fourcc(b'm', b'o', b'o', b'v');
const MOOF: u32 = fourcc(b'm', b'o', b'o', b'f');
const MVEX: u32 = fourcc(b'm', b'v', b'e', b'x');
const TRAK: u32 = fourcc(b't', b'r', b'a', b'k');
const MDIA: u32 = fourcc(b'm', b'd', b'i', b'a');
const MINF: u32 = fourcc(b'm', b'i', b'n', b'f');
const STBL: u32 = fourcc(b's', b't', b'b', b'l');
const MVHD: u32 = fourcc(b'm', b'v', b'h', b'd');
const MDHD: u32 = fourcc(b'm', b'd', b'h', b'd');
const HDLR: u32 = fourcc(b'h', b'd', b'l', b'r');
const STSD: u32 = fourcc(b's', b't', b's', b'd');
const STSZ: u32 = fourcc(b's', b't', b's', b'z');
const STCO: u32 = fourcc(b's', b't', b'c', b'o');
const CO64: u32 = fourcc(b'c', b'o', b'6', b'4');
const STSC: u32 = fourcc(b's', b't', b's', b'c');
const STTS: u32 = fourcc(b's', b't', b't', b's');
const STSS: u32 = fourcc(b's', b't', b's', b's');
const STZ2: u32 = fourcc(b's', b't', b'z', b'2');
const VIDE: u32 = fourcc(b'v', b'i', b'd', b'e');
const SOUN: u32 = fourcc(b's', b'o', b'u', b'n');
const AVCC: u32 = fourcc(b'a', b'v', b'c', b'C');
const WAVE: u32 = fourcc(b'w', b'a', b'v', b'e');
const ALAC: u32 = fourcc(b'a', b'l', b'a', b'c');
const ESDS: u32 = fourcc(b'e', b's', b'd', b's');

fn be32(p: &[u8]) -> u32 {
    u32::from(p[0]) << 24 | u32::from(p[1]) << 16 | u32::from(p[2]) << 8 | u32::from(p[3])
}

fn be16(p: &[u8]) -> u16 {
    (u16::from(p[0]) << 8) | u16::from(p[1])
}

struct Ctx<'a> {
    rd: &'a mut dyn Mp4Read,
    fsize: u32,
    o: &'a mut Mp4Info,
    err: u8,
    // 지금 보는 트랙
    handler: u32,
    mdts: u32,
    mddur: u32,
    nsamp: u32,
    entry: u32,
    tw: u16,
    th: u16,
    prof: u8,
    lvl: u8,
    aobj: u8,
    ach: u16,
    arate: u32,
    mvts: u32,
    mvdur: u32,
    tb_stsz: u32,
    tb_stco: u32,
    tb_co64: u32,
    tb_stsc: u32,
    tb_stts: u32,
    tb_stss: u32,
    tb_avcc: u32,
    tb_avcc_len: u32,
    tb_asc: u32,
    asc_len: u32,
    boxes: i32,
    last_top: u32,
    ntop: u32,
}

impl Ctx<'_> {
    /// 범위를 지켜 읽기: 성공 `true` (C 의 `rd(...) == 0`)
    fn rd(&mut self, off: u32, b: &mut [u8]) -> bool {
        let n = b.len() as u32;
        if off > self.fsize || n > self.fsize - off {
            return false;
        }
        self.rd.read(off, b)
    }

    /// stsd 의 첫 항목: `off` = 항목(크기·종류) 시작
    fn sample_entry(&mut self, off: u32, boxend: u32) {
        let mut h = [0u8; 0x60];
        let n = if boxend.wrapping_sub(off) < 0x60 { boxend.wrapping_sub(off) } else { 0x60 };
        if n < 16 || !self.rd(off, &mut h[..n as usize]) {
            return;
        }
        self.entry = be32(&h[4..]);
        if self.handler == VIDE && n >= 0x30 {
            self.tw = be16(&h[8 + 24..]);
            self.th = be16(&h[8 + 26..]);
            // 안쪽 상자 (avcC 등): 항목 본체는 8 + 78 바이트 뒤
            let mut p = off.wrapping_add(8 + 78);
            while p.wrapping_add(8) <= boxend {
                let mut b = [0u8; 16];
                if !self.rd(p, &mut b[..8]) {
                    break;
                }
                let sz = be32(&b);
                let ty = be32(&b[4..]);
                if sz < 8 || sz > boxend.wrapping_sub(p) {
                    break;
                }
                if ty == AVCC && sz >= 13 && self.rd(p + 8, &mut b[..4]) {
                    self.prof = b[1];
                    self.lvl = b[3];
                    self.tb_avcc = p + 8;
                    self.tb_avcc_len = sz - 8;
                }
                p = p.wrapping_add(sz);
            }
        } else if self.handler == SOUN && n >= 0x20 {
            self.ach = be16(&h[8 + 16..]);
            self.arate = u32::from(be16(&h[8 + 24..])); // 채널·표본 수 (16.16 의 위쪽 16비트)
            let ver = be16(&h[8 + 8..]); // QuickTime(MOV) 소리 항목은 버전 1·2 면 머리가 더 길다 (+16, +36 바이트)
            let mut p = off.wrapping_add(8 + 28 + if ver == 1 { 16 } else if ver == 2 { 36 } else { 0 });
            while p.wrapping_add(8) <= boxend {
                let mut b = [0u8; 64];
                if !self.rd(p, &mut b[..8]) {
                    break;
                }
                let sz = be32(&b);
                let ty = be32(&b[4..]);
                if sz < 8 || sz > boxend.wrapping_sub(p) {
                    break;
                }
                if ty == WAVE {
                    p = p.wrapping_add(8); // MOV 는 esds 가 'wave' 상자 안에 있음 → 안으로 들어감
                    continue;
                }
                if ty == ALAC && sz >= 8 + 4 + 24 {
                    // ALAC: 마법 쿠키 = 버전·플래그 4 뒤 ALACSpecificConfig 24바이트
                    self.tb_asc = p + 8 + 4;
                    self.asc_len = 24;
                }
                if ty == ESDS && sz >= 12 + 2 {
                    let m = if sz - 8 < 64 { sz - 8 } else { 64 } as usize;
                    if self.rd(p + 8, &mut b[..m]) {
                        // 버전·플래그 4 뒤 ES_Descr(03) → DecoderConfig(04) → 객체 종류, 이어서 DecoderSpecificInfo(05) = AudioSpecificConfig
                        let mut i = 4usize;
                        for _ in 0..3 {
                            if i >= m {
                                break;
                            }
                            let tag = b[i];
                            i += 1;
                            let mut len = 0u32;
                            let mut k = 0;
                            while i < m && k < 4 {
                                let x = b[i];
                                i += 1;
                                len = len << 7 | u32::from(x & 0x7F);
                                k += 1;
                                if x & 0x80 == 0 {
                                    break;
                                }
                            }
                            if tag == 0x03 {
                                i += 3;
                            } else if tag == 0x04 {
                                if i < m {
                                    self.aobj = b[i];
                                }
                                i += 13;
                            } else if tag == 0x05 {
                                if len != 0 && len <= 32 && i + len as usize <= m {
                                    self.tb_asc = p + 8 + i as u32;
                                    self.asc_len = len;
                                }
                                break;
                            } else {
                                break;
                            }
                        }
                    }
                }
                p = p.wrapping_add(sz);
            }
        }
    }

    fn finish_track(&mut self) {
        if self.handler == VIDE && self.o.vcodec == 0 {
            let o = &mut *self.o;
            o.vcodec = self.entry;
            o.width = self.tw;
            o.height = self.th;
            o.nframes = self.nsamp;
            o.avc_profile = self.prof;
            o.avc_level = self.lvl;
            o.timescale = self.mdts;
            o.tb_stsz = self.tb_stsz;
            o.tb_stco = self.tb_stco;
            o.tb_co64 = self.tb_co64;
            o.tb_stsc = self.tb_stsc;
            o.tb_stts = self.tb_stts;
            o.tb_stss = self.tb_stss;
            o.tb_avcc = self.tb_avcc;
            o.tb_avcc_len = self.tb_avcc_len;
            let ts = if self.mdts != 0 { self.mdts } else { self.mvts };
            let du = if self.mdts != 0 { self.mddur } else { self.mvdur };
            if ts != 0 {
                o.dur_ms = (u64::from(du) * 1000 / u64::from(ts)) as u32;
                if du != 0 {
                    o.fps100 = (u64::from(self.nsamp) * u64::from(ts) * 100 / u64::from(du)) as u32;
                }
            }
        } else if self.handler == SOUN && self.o.acodec == 0 {
            let o = &mut *self.o;
            o.acodec = self.entry;
            o.has_audio = 1;
            o.aac_obj = self.aobj;
            o.channels = self.ach;
            o.rate = self.arate;
            o.ta_stsz = self.tb_stsz;
            o.ta_stco = self.tb_stco;
            o.ta_co64 = self.tb_co64;
            o.ta_stsc = self.tb_stsc;
            o.ta_asc = self.tb_asc;
            o.ta_asc_len = self.asc_len;
            o.a_timescale = self.mdts;
        }
    }

    fn walk(&mut self, start: u32, end: u32, depth: i32) {
        let mut p = start;
        while p.wrapping_add(8) <= end && {
            let ok = self.boxes < 4096;
            self.boxes += 1;
            ok
        } {
            let mut h = [0u8; 16];
            let want = if 16 > end - p { end - p } else { 16 } as usize;
            if !self.rd(p, &mut h[..want]) {
                self.err = MP4E_READ;
                return;
            }
            let mut sz = be32(&h);
            let ty = be32(&h[4..]);
            let mut hl = 8u32;
            if sz == 1 {
                if end - p < 16 {
                    break;
                }
                sz = if be32(&h[8..]) != 0 { end - p } else { be32(&h[12..]) };
                hl = 16;
            } else if sz == 0 {
                sz = end - p;
            }
            if sz < hl || sz > end - p {
                if depth == 0 && sz > end - p {
                    sz = end - p; // 최상위 마지막 상자가 잘린 파일은 가능한 데까지
                } else {
                    break;
                }
            }
            let body = p + hl;
            let bend = p + sz;
            let mut b = [0u8; 32];
            if depth == 0 {
                self.last_top = ty;
                self.ntop += 1;
            }
            match ty {
                MOOV => self.walk(body, bend, depth + 1),
                MOOF | MVEX => self.o.fragmented = 1,
                TRAK => {
                    self.handler = 0;
                    self.mdts = 0;
                    self.mddur = 0;
                    self.nsamp = 0;
                    self.entry = 0;
                    self.tw = 0;
                    self.th = 0;
                    self.prof = 0;
                    self.lvl = 0;
                    self.aobj = 0;
                    self.ach = 0;
                    self.arate = 0;
                    self.tb_stsz = 0;
                    self.tb_stco = 0;
                    self.tb_co64 = 0;
                    self.tb_stsc = 0;
                    self.tb_stts = 0;
                    self.tb_stss = 0;
                    self.tb_avcc = 0;
                    self.tb_avcc_len = 0;
                    self.tb_asc = 0;
                    self.asc_len = 0;
                    self.walk(body, bend, depth + 1);
                    self.finish_track();
                }
                MDIA | MINF | STBL => {
                    if depth < 6 {
                        self.walk(body, bend, depth + 1);
                    }
                }
                MVHD => {
                    if bend - body >= 20 && self.rd(body, &mut b[..20]) {
                        if b[0] == 1 {
                            if bend - body >= 32 && self.rd(body, &mut b[..32]) {
                                self.mvts = be32(&b[20..]);
                                self.mvdur = be32(&b[28..]);
                            }
                        } else {
                            self.mvts = be32(&b[12..]);
                            self.mvdur = be32(&b[16..]);
                        }
                    }
                }
                MDHD => {
                    let n = if 32 > bend - body { bend - body } else { 32 } as usize;
                    if bend - body >= 24 && self.rd(body, &mut b[..n]) {
                        if b[0] == 1 {
                            if bend - body >= 32 {
                                self.mdts = be32(&b[20..]);
                                self.mddur = be32(&b[28..]);
                            }
                        } else {
                            self.mdts = be32(&b[12..]);
                            self.mddur = be32(&b[16..]);
                        }
                    }
                }
                HDLR => {
                    // MOV 는 minf 안에도 hdlr('alis')가 있어 처음 것만
                    if self.handler == 0 && bend - body >= 12 && self.rd(body, &mut b[..12]) {
                        self.handler = be32(&b[8..]);
                    }
                }
                STSD => {
                    if bend - body >= 8 + 16 {
                        self.sample_entry(body + 8, bend);
                    }
                }
                STSZ => {
                    if bend - body >= 12 && self.rd(body, &mut b[..12]) {
                        self.nsamp = be32(&b[8..]);
                        self.tb_stsz = body;
                    }
                }
                STCO => self.tb_stco = body,
                CO64 => self.tb_co64 = body,
                STSC => self.tb_stsc = body,
                STTS => self.tb_stts = body,
                STSS => self.tb_stss = body,
                #[allow(clippy::collapsible_match)]
                STZ2 => {
                    if bend - body >= 12 && self.rd(body, &mut b[..12]) {
                        self.nsamp = be32(&b[8..]);
                    }
                }
                _ => {}
            }
            if self.err != 0 {
                return;
            }
            p = bend;
        }
    }
}

/// 이름이 `.mp4` `.m4v` `.mov` `.avi` `.mkv` 이면 `true` (9.0.23 `mp4_name_is`)
pub fn name_is(name: &[u8]) -> bool {
    let l = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    if l < 5 || name[l - 4] != b'.' {
        return false;
    }
    let u = |c: u8| c.to_ascii_uppercase();
    let (a, b, d) = (u(name[l - 3]), u(name[l - 2]), u(name[l - 1]));
    (a == b'M' && b == b'P' && d == b'4') || (a == b'M' && b == b'4' && d == b'V') || (a == b'M' && b == b'O' && d == b'V') || (a == b'A' && b == b'V' && d == b'I') || (a == b'M' && b == b'K' && d == b'V')
}

/// 파일을 훑어 `out` 을 채운다. 성공 시 [`MP4E_NONE`], 아니면 오류 코드 (`out` 은 읽은 만큼 채워 둠) (9.0.23 `mp4_probe`)
pub fn probe(rd: &mut dyn Mp4Read, size: u32, out: &mut Mp4Info) -> u8 {
    if avi::is(rd, size) {
        // AVI: MJPEG·MPEG-4 + PCM·AC3
        *out = Mp4Info::default();
        let mut a = avi::AviInfo::default();
        let e = avi::parse(rd, size, &mut a, None);
        if e != MP4E_NONE {
            return e;
        }
        out.avi = 1;
        out.width = a.w as u16;
        out.height = a.h as u16;
        out.nframes = a.nv;
        out.timescale = 1000;
        out.fps100 = (u64::from(a.rate) * 100 / u64::from(a.scale)) as u32;
        out.dur_ms = (u64::from(a.nv) * 1000 * u64::from(a.scale) / u64::from(a.rate)) as u32;
        out.has_audio = a.has_audio as u8;
        out.channels = a.ach as u16;
        out.rate = a.arate;
        if a.has_audio != 0 {
            out.acodec = a.atag as u32;
        }
        let v = a.vfcc & 0xDFDF_DFDF; // 대문자로
        out.vcodec = 0x4D4A_5047; // 'MJPG'
        if avi::is_mpeg4(a.vfcc) {
            out.vcodec = 0x5856_4944; // 'XVID'
            return MP4E_NONE;
        }
        if v != 0x4750_4A4D && v != 0x3149_5641 /* AVI1 */ && v != 0x4745_504A /* JPEG */ {
            out.vcodec = a.vfcc;
            return MP4E_VCODEC;
        }
        return MP4E_NONE;
    }
    if crate::mkv::is(rd, size) {
        return probe_mkv(rd, size, out);
    }
    *out = Mp4Info::default();
    let mut c = Ctx {
        rd,
        fsize: size,
        o: out,
        err: 0,
        handler: 0,
        mdts: 0,
        mddur: 0,
        nsamp: 0,
        entry: 0,
        tw: 0,
        th: 0,
        prof: 0,
        lvl: 0,
        aobj: 0,
        ach: 0,
        arate: 0,
        mvts: 0,
        mvdur: 0,
        tb_stsz: 0,
        tb_stco: 0,
        tb_co64: 0,
        tb_stsc: 0,
        tb_stts: 0,
        tb_stss: 0,
        tb_avcc: 0,
        tb_avcc_len: 0,
        tb_asc: 0,
        asc_len: 0,
        boxes: 0,
        last_top: 0,
        ntop: 0,
    };
    let mut h = [0u8; 16];
    if size < 16 || !c.rd(0, &mut h) {
        return MP4E_READ;
    }
    let t = be32(&h[4..]); // 맨 앞 상자는 ftyp 이거나 (MOV 는) moov/mdat/wide/free
    if t != fourcc(b'f', b't', b'y', b'p') && t != MOOV && t != fourcc(b'm', b'd', b'a', b't') && t != fourcc(b'w', b'i', b'd', b'e') && t != fourcc(b'f', b'r', b'e', b'e') && t != fourcc(b's', b'k', b'i', b'p') {
        return MP4E_READ;
    }
    c.walk(0, size, 0);
    let (last, ntop, mvts, boxes, err) = (c.last_top, c.ntop, c.mvts, c.boxes, c.err);
    let o = &mut *c.o;
    o.dbg_last = last;
    o.dbg_top = ntop;
    o.dbg_mvts = mvts;
    o.dbg_boxes = if boxes > 65535 { 65535 } else { boxes as u16 };
    if err != 0 {
        return err;
    }
    if o.vcodec == 0 && o.has_audio == 0 && o.width == 0 {
        return if o.fragmented != 0 {
            MP4E_NOMOOV
        } else if mvts != 0 {
            MP4E_NOVIDEO
        } else {
            MP4E_NOMOOV
        };
    }
    if o.vcodec == 0 {
        return MP4E_NOVIDEO;
    }
    if o.vcodec != fourcc(b'a', b'v', b'c', b'1') && o.vcodec != fourcc(b'a', b'v', b'c', b'3') && o.vcodec != fourcc(b'm', b'p', b'4', b'v') && o.vcodec != fourcc(b'm', b'p', b'g', b'1') {
        return MP4E_VCODEC;
    }
    if o.nframes == 0 && o.fragmented != 0 {
        return MP4E_NOMOOV;
    }
    if o.width == 0 || o.height == 0 || o.nframes == 0 {
        return MP4E_READ;
    }
    MP4E_NONE
}

/// MKV: 머리만 읽음. 영상 샘플 수(`nframes`)는 길이와 프레임 길이로 어림
fn probe_mkv(rd: &mut dyn Mp4Read, size: u32, out: &mut Mp4Info) -> u8 {
    *out = Mp4Info::default();
    let Some(h) = crate::mkv::head(rd, size) else { return MP4E_READ };
    out.mkv = 1;
    if h.video.num == 0 {
        return MP4E_NOVIDEO;
    }
    out.vcodec = h.video.codec;
    out.width = h.width.min(65535) as u16;
    out.height = h.height.min(65535) as u16;
    out.timescale = 1000;
    out.dur_ms = h.dur_ms;
    let ns = if h.video.frame_ns != 0 { h.video.frame_ns } else { 33_366_667 };
    out.fps100 = (100_000_000_000 / ns).min(100_000) as u32;
    out.nframes = (u64::from(h.dur_ms) * 1_000_000 / ns).clamp(1, u64::from(u32::MAX)) as u32;
    if h.audio.num != 0 {
        out.has_audio = 1;
        out.acodec = h.audio.codec;
        out.channels = h.channels.min(65535) as u16;
        out.rate = h.rate;
        out.a_timescale = h.rate;
        out.ta_asc = h.audio.cp;
        out.ta_asc_len = h.audio.cp_len;
        if h.audio.codec == fourcc(b'm', b'p', b'4', b'a') {
            out.aac_obj = 0x40;
        }
    }
    if out.vcodec != fourcc(b'a', b'v', b'c', b'1') {
        return MP4E_VCODEC;
    }
    if h.video.cp_len < 8 || out.width == 0 || out.height == 0 {
        return MP4E_READ;
    }
    let mut a = [0u8; 4];
    if !rd.read(h.video.cp, &mut a) {
        return MP4E_READ;
    }
    out.avc_profile = a[1];
    out.avc_level = a[3];
    out.tb_avcc = h.video.cp;
    out.tb_avcc_len = h.video.cp_len;
    MP4E_NONE
}

/// 영상 크기 한도 (9.0.23 `mp4limits.h`)
pub const LIM_MAX_WIDTH: u32 = 1920;
/// 1080 줄 영상은 16줄 단위로 1088 로 해독됨
pub const LIM_MAX_HEIGHT: u32 = 1088;

/// 크기를 받을 수 있는가 (잘라 낸 뒤의 크기 기준)
pub const fn lim_size_ok(width: u32, height: u32) -> bool {
    width != 0 && height != 0 && width <= LIM_MAX_WIDTH && height <= LIM_MAX_HEIGHT
}

/// 해독 그림 한 장(YUV 4:2:0)을 담는 데 필요한 바이트 (짝수로 올림 + 여유)
pub const fn lim_picture_bytes(width: u32, height: u32) -> u32 {
    let w = (width + 1) & !1;
    let h = (height + 1) & !1;
    w * h * 3 / 2 + 4096
}

/// 한계 크기 그림 담는 자리
pub const LIM_PICTURE_BYTES_MAX: u32 = LIM_MAX_WIDTH * LIM_MAX_HEIGHT * 3 / 2 + 4096;

/// `mp4p_open` 이 코드 4 를 돌려준 "이유 번호"(`mp4play.c` pwhy)를 사용자에게 보일 오류 코드로 바꿈:
/// 2·10 = 크기 한도 초과 → 13, 5~9 = 해독기를 못 열었거나 첫 화면을 못 만듦 → 14, 그 밖 = 4 그대로
pub const fn lim_error_from_why(why: i32) -> u8 {
    if why == 2 || why == 10 {
        return MP4E_TOOBIG;
    }
    if why >= 5 && why <= 9 {
        return MP4E_DECODE;
    }
    MP4E_PROFILE
}

/// 화면에 안 나올 프레임 중 해독을 건너뛰어도 되는 것을 가리는 규칙 (9.0.23 `mp4skip.c`).
/// 다른 프레임이 참조하지 않는 일반 조각(nal_unit_type 1, nal_ref_idc 0)은 건너뛰어도 뒤 프레임 해독에 영향이 없다.
pub mod skip {
    /// 일반(IDR 아닌) 조각
    pub const NAL_NONIDR_SLICE: i32 = 1;

    /// NAL 첫 바이트에서 종류(0~31)
    pub const fn nal_type(h: u8) -> i32 {
        (h & 31) as i32
    }

    /// NAL 첫 바이트에서 참조 등급(0~3)
    pub const fn nal_ref_idc(h: u8) -> i32 {
        ((h >> 5) & 3) as i32
    }

    /// 이 샘플(NAL 첫 바이트 = `first_nal_header`)의 해독을 건너뛰어도 되는가.
    /// `later_in_window` = 이번 호출에서 이 샘플 뒤에 더 해독할 샘플이 있음(마지막이면 화면에 나올 수 있어 건너뛰지 않음)
    pub const fn can_skip(enabled: bool, first_nal_header: u8, later_in_window: bool) -> bool {
        if !enabled || !later_in_window {
            return false;
        }
        nal_type(first_nal_header) == NAL_NONIDR_SLICE && nal_ref_idc(first_nal_header) == 0
    }
}


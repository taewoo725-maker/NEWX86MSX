// made in Kim.T.W. 수정일 : 2026-12-30
//! MKV(Matroska) 풀기: 머리(Info·Tracks)만 읽어 열고, 블록 위치는 **재생하면서 조금씩** 걸어가며 얻는다 (MP4 같은 위치 표가 없어 통째로 훑으면 오래 걸림).
//! 탐색은 Cues(찾아보기 표)가 있으면 그것으로, 없으면 Cluster 를 건너뛰며 찾는다. 해독은 안 한다.
//! 영상은 H.264, 소리는 AAC 와 PCM 16비트만. 압축(ContentEncoding)된 트랙은 고르지 않는다.

use crate::mp4info::Mp4Read;

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEKHEAD: u32 = 0x114D_9B74;
const SEEK: u32 = 0x4DBB;
const SEEKID: u32 = 0x53AB;
const SEEKPOS: u32 = 0x53AC;
const INFO: u32 = 0x1549_A966;
const TSSCALE: u32 = 0x2A_D7B1;
const DURATION: u32 = 0x4489;
const TRACKS: u32 = 0x1654_AE6B;
const TRACKENTRY: u32 = 0xAE;
const TRACKNUM: u32 = 0xD7;
const TRACKTYPE: u32 = 0x83;
const CODECID: u32 = 0x86;
const CODECPRIV: u32 = 0x63A2;
const DEFDUR: u32 = 0x23_E383;
const VIDEO: u32 = 0xE0;
const PIXW: u32 = 0xB0;
const PIXH: u32 = 0xBA;
const AUDIO: u32 = 0xE1;
const SFREQ: u32 = 0xB5;
const CHANNELS: u32 = 0x9F;
const BITDEPTH: u32 = 0x6264;
const ENCODINGS: u32 = 0x6D80;
const CUES: u32 = 0x1C53_BB6B;
const CUEPOINT: u32 = 0xBB;
const CUETIME: u32 = 0xB3;
const CUETRACKPOS: u32 = 0xB7;
const CUETRACK: u32 = 0xF7;
const CUECLUSTER: u32 = 0xF1;
const CLUSTER: u32 = 0x1F43_B675;
const TIMESTAMP: u32 = 0xE7;
const SIMPLEBLOCK: u32 = 0xA3;
const BLOCKGROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const REFBLOCK: u32 = 0xFB;

/// 크기를 모르는 원소 (방송 녹화 등)
const UNKNOWN: u64 = u64::MAX;

/// 원소 머리: (ID, 내용 시작, 내용 길이)
#[derive(Clone, Copy)]
struct El {
    id: u32,
    at: u32,
    len: u64,
}

impl El {
    /// 다음 원소 위치 (`end` 를 넘으면 `end`)
    fn next(&self, end: u32) -> u32 {
        if self.len >= u64::from(end - self.at) { end } else { self.at + self.len as u32 }
    }
}

/// 가변 길이 정수: (값, 바이트 수). `keep` = 길이 표시 비트를 남김(ID)
fn vint(b: &[u8], keep: bool) -> Option<(u64, usize)> {
    let first = *b.first()?;
    if first == 0 {
        return None;
    }
    let n = first.leading_zeros() as usize + 1;
    if b.len() < n {
        return None;
    }
    let mask = if keep { 0xFF } else { 0xFFu8.checked_shr(n as u32).unwrap_or(0) };
    let mut v = u64::from(first & mask);
    for &c in &b[1..n] {
        v = v << 8 | u64::from(c);
    }
    if !keep && v == (1u64 << (7 * n)) - 1 {
        v = UNKNOWN;
    }
    Some((v, n))
}

enum Got {
    El(El),
    /// 읽기가 아직 안 옴 (또는 실패)
    Wait,
    /// 끝이거나 깨짐
    End,
}

fn element(rd: &mut dyn Mp4Read, off: u32, end: u32) -> Got {
    if end.saturating_sub(off) < 2 {
        return Got::End;
    }
    let mut h = [0u8; 12];
    let n = (end - off).min(12) as usize;
    if !rd.read(off, &mut h[..n]) {
        return Got::Wait;
    }
    let Some((id, a)) = vint(&h[..n], true) else { return Got::End };
    let Some((len, b)) = vint(&h[a..n], false) else { return Got::End };
    if a > 4 {
        return Got::End;
    }
    Got::El(El { id: id as u32, at: off + (a + b) as u32, len })
}

/// `at..end` 의 자식 원소를 차례로. 읽기 실패·끝이면 `None`
fn child(rd: &mut dyn Mp4Read, pos: &mut u32, end: u32) -> Option<El> {
    let Got::El(e) = element(rd, *pos, end) else { return None };
    *pos = e.next(end);
    Some(e)
}

fn uint(rd: &mut dyn Mp4Read, e: El) -> u64 {
    let mut b = [0u8; 8];
    let n = e.len.min(8) as usize;
    if !rd.read(e.at, &mut b[..n]) {
        return 0;
    }
    b[..n].iter().fold(0, |v, &c| v << 8 | u64::from(c))
}

fn float(rd: &mut dyn Mp4Read, e: El) -> f64 {
    let mut b = [0u8; 8];
    match e.len {
        4 if rd.read(e.at, &mut b[..4]) => f64::from(f32::from_be_bytes([b[0], b[1], b[2], b[3]])),
        8 if rd.read(e.at, &mut b) => f64::from_be_bytes(b),
        _ => 0.0,
    }
}

/// 트랙 하나
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Track {
    /// 트랙 번호 (0 = 없음)
    pub num: u32,
    /// MP4 와 같은 4글자 ('avc1'·'mp4a'·'sowt'), 모르는 코덱은 'xxxx'
    pub codec: u32,
    /// CodecPrivate 의 파일 위치·길이 (H.264 = avcC, AAC = AudioSpecificConfig)
    pub cp: u32,
    pub cp_len: u32,
    /// 프레임 하나의 길이 (ns, 모르면 0)
    pub frame_ns: u64,
}

/// 머리에서 읽은 것
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Head {
    pub video: Track,
    pub audio: Track,
    pub width: u32,
    pub height: u32,
    pub rate: u32,
    pub channels: u32,
    pub bits: u32,
    pub dur_ms: u32,
    /// TimestampScale (ns)
    pub scale: u64,
    /// Segment 내용 시작 (SeekHead·Cues 의 위치 기준)
    pub seg: u32,
    /// 첫 Cluster 위치
    pub first: u32,
    /// Cues 원소 위치 (0 = 없음)
    pub cues: u32,
}

/// EBML 머리로 시작하는가
pub fn is(rd: &mut dyn Mp4Read, size: u32) -> bool {
    let mut h = [0u8; 4];
    size >= 32 && rd.read(0, &mut h) && u32::from_be_bytes(h) == EBML
}

fn track(rd: &mut dyn Mp4Read, e: El, end: u32, o: &mut Head) {
    let stop = e.next(end);
    let mut p = e.at;
    let (mut num, mut typ, mut packed) = (0u32, 0u64, false);
    let mut t = Track::default();
    let mut id = [0u8; 32];
    let mut idn = 0;
    let (mut w, mut h, mut hz, mut ch, mut bits) = (0u32, 0u32, 8000f64, 1u32, 0u32);
    while let Some(c) = child(rd, &mut p, stop) {
        match c.id {
            TRACKNUM => num = uint(rd, c) as u32,
            TRACKTYPE => typ = uint(rd, c),
            CODECID => {
                idn = c.len.min(32) as usize;
                if !rd.read(c.at, &mut id[..idn]) {
                    idn = 0;
                }
            }
            CODECPRIV => {
                t.cp = c.at;
                t.cp_len = c.len.min(u64::from(stop - c.at)) as u32;
            }
            DEFDUR => t.frame_ns = uint(rd, c),
            ENCODINGS => packed = true,
            VIDEO | AUDIO => {
                let s = c.next(stop);
                let mut q = c.at;
                while let Some(v) = child(rd, &mut q, s) {
                    match v.id {
                        PIXW => w = uint(rd, v) as u32,
                        PIXH => h = uint(rd, v) as u32,
                        SFREQ => hz = float(rd, v),
                        CHANNELS => ch = uint(rd, v) as u32,
                        BITDEPTH => bits = uint(rd, v) as u32,
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let id = id[..idn].split(|&c| c == 0).next().unwrap_or(&[]);
    t.num = num;
    t.codec = match id {
        b"V_MPEG4/ISO/AVC" => u32::from_be_bytes(*b"avc1"),
        b"A_AAC" => u32::from_be_bytes(*b"mp4a"),
        b"A_PCM/INT/LIT" if bits == 16 => u32::from_be_bytes(*b"sowt"),
        _ => u32::from_be_bytes(*b"xxxx"),
    };
    if packed {
        t.codec = u32::from_be_bytes(*b"xxxx");
    }
    let known = t.codec != u32::from_be_bytes(*b"xxxx");
    if typ == 1 && o.video.num == 0 {
        o.video = t;
        o.width = w;
        o.height = h;
    } else if typ == 2 && (o.audio.num == 0 || (known && o.audio.codec == u32::from_be_bytes(*b"xxxx"))) {
        // 소리 트랙이 여럿이면 낼 수 있는 첫 트랙
        o.audio = t;
        o.rate = hz as u32;
        o.channels = ch;
        o.bits = bits;
    }
}

/// 머리를 읽는다 (첫 Cluster 앞까지). MKV 가 아니거나 깨졌으면 `None`
pub fn head(rd: &mut dyn Mp4Read, size: u32) -> Option<Head> {
    let mut p = 0u32;
    let h = child(rd, &mut p, size)?;
    if h.id != EBML {
        return None;
    }
    let seg = child(rd, &mut p, size)?;
    if seg.id != SEGMENT {
        return None;
    }
    let end = seg.next(size);
    let mut o = Head { seg: seg.at, scale: 1_000_000, ..Head::default() };
    let mut dur = 0f64;
    let mut p = seg.at;
    for _ in 0..256 {
        let start = p;
        let Got::El(e) = element(rd, p, end) else { return None };
        p = e.next(end);
        let stop = p;
        let mut q = e.at;
        match e.id {
            CLUSTER => {
                o.first = start;
                break;
            }
            CUES => o.cues = start,
            SEEKHEAD => {
                while let Some(s) = child(rd, &mut q, stop) {
                    if s.id != SEEK {
                        continue;
                    }
                    let (mut r, rstop) = (s.at, s.next(stop));
                    let (mut id, mut pos) = (0u64, 0u64);
                    while let Some(c) = child(rd, &mut r, rstop) {
                        match c.id {
                            SEEKID => id = uint(rd, c),
                            SEEKPOS => pos = uint(rd, c),
                            _ => {}
                        }
                    }
                    if id == u64::from(CUES) && o.cues == 0 && pos < u64::from(size - o.seg) {
                        o.cues = o.seg + pos as u32;
                    }
                }
            }
            INFO => {
                while let Some(c) = child(rd, &mut q, stop) {
                    match c.id {
                        TSSCALE => o.scale = uint(rd, c).max(1),
                        DURATION => dur = float(rd, c),
                        _ => {}
                    }
                }
            }
            TRACKS => {
                while let Some(c) = child(rd, &mut q, stop) {
                    if c.id == TRACKENTRY {
                        track(rd, c, stop, &mut o);
                    }
                }
            }
            _ => {}
        }
    }
    if o.first == 0 {
        return None;
    }
    o.dur_ms = (dur * o.scale as f64 / 1_000_000.0) as u32;
    Some(o)
}

fn ms_of(ticks: u64, scale: u64) -> u32 {
    (ticks.saturating_mul(scale) / 1_000_000).min(u64::from(u32::MAX)) as u32
}

/// 블록 한 프레임
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frame {
    pub off: u32,
    pub size: u32,
    /// 보이는 시각 (ms)
    pub ms: u32,
    pub key: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Frame(Frame),
    /// 읽기가 아직 — 다시 부르면 이어서
    Wait,
    End,
}

/// 묶인(lacing) 프레임 최대
const LACE: usize = 256;

/// 한 트랙의 프레임을 차례로 얻는다
#[derive(Debug)]
pub struct Walker {
    pos: u32,
    end: u32,
    track: u32,
    scale: u64,
    frame_ns: u64,
    cluster: u64,
    /// 묶음에서 아직 안 준 프레임
    lace: [u32; LACE],
    ln: usize,
    li: usize,
    loff: u32,
    lms: u32,
    lkey: bool,
}

impl Walker {
    /// `at` = Cluster 위치
    pub fn new(at: u32, size: u32, track: &Track, scale: u64) -> Self {
        Self { pos: at, end: size, track: track.num, scale, frame_ns: track.frame_ns, cluster: 0, lace: [0; LACE], ln: 0, li: 0, loff: 0, lms: 0, lkey: false }
    }

    fn laced(&mut self) -> Frame {
        let i = self.li;
        let f = Frame { off: self.loff, size: self.lace[i], ms: self.lms.saturating_add(((i as u64).saturating_mul(self.frame_ns) / 1_000_000) as u32), key: self.lkey };
        self.loff += f.size;
        self.li += 1;
        f
    }

    /// 블록 내용 `at..stop`: 내 트랙이면 프레임 표를 채움. `None` = 읽기 아직
    fn block(&mut self, rd: &mut dyn Mp4Read, at: u32, stop: u32, key: Option<bool>) -> Option<bool> {
        let mut h = [0u8; 16];
        let n = (stop - at).min(16) as usize;
        if !rd.read(at, &mut h[..n]) {
            return None;
        }
        let Some((tn, a)) = vint(&h[..n], false) else { return Some(false) };
        if tn != u64::from(self.track) || n < a + 3 {
            return Some(false);
        }
        let rel = i16::from_be_bytes([h[a], h[a + 1]]);
        let flags = h[a + 2];
        let mut p = at + a as u32 + 3;
        let ms = ms_of(self.cluster.saturating_add_signed(i64::from(rel)), self.scale);
        let lacing = (flags >> 1) & 3;
        let mut sizes = [0u32; LACE];
        let count;
        if lacing == 0 {
            count = 1;
            sizes[0] = stop - p;
        } else {
            // 묶음 머리 (Xiph 는 프레임마다 255 의 몫이 붙어 김)
            let mut b = [0u8; 2048];
            let m = (stop - p).min(2048) as usize;
            if m == 0 {
                return Some(false);
            }
            if !rd.read(p, &mut b[..m]) {
                return None;
            }
            count = usize::from(b[0]) + 1;
            let mut q = 1usize;
            let mut total = 0u32;
            match lacing {
                1 => {
                    // Xiph
                    for s in sizes.iter_mut().take(count - 1) {
                        loop {
                            if q >= m {
                                return Some(false);
                            }
                            let v = b[q];
                            q += 1;
                            *s = s.saturating_add(u32::from(v));
                            if v != 255 {
                                break;
                            }
                        }
                        total = total.saturating_add(*s);
                    }
                }
                3 => {
                    // EBML: 첫 크기 + 차이(부호 있음)
                    let mut prev = 0i64;
                    for (i, s) in sizes.iter_mut().take(count - 1).enumerate() {
                        let Some((v, l)) = vint(&b[q.min(m)..m], false) else { return Some(false) };
                        q += l;
                        prev = if i == 0 { v as i64 } else { prev + v as i64 - ((1i64 << (7 * l - 1)) - 1) };
                        if prev < 0 || prev > i64::from(u32::MAX) {
                            return Some(false);
                        }
                        *s = prev as u32;
                        total = total.saturating_add(*s);
                    }
                }
                _ => {}
            }
            p += q as u32;
            let left = stop.saturating_sub(p);
            if lacing == 2 {
                for s in sizes.iter_mut().take(count) {
                    *s = left / count as u32;
                }
            } else {
                if total > left {
                    return Some(false);
                }
                sizes[count - 1] = left - total;
            }
        }
        self.lace = sizes;
        self.ln = count;
        self.li = 0;
        self.loff = p;
        self.lms = ms;
        self.lkey = key.unwrap_or(flags & 0x80 != 0);
        Some(true)
    }

    /// 다음 프레임. 한 번에 원소를 4096 개까지 지남 (넘으면 [`Step::Wait`] — 다시 부르면 이어서)
    pub fn next(&mut self, rd: &mut dyn Mp4Read) -> Step {
        for _ in 0..4096 {
            if self.li < self.ln {
                return Step::Frame(self.laced());
            }
            let e = match element(rd, self.pos, self.end) {
                Got::El(e) => e,
                Got::Wait => return Step::Wait,
                Got::End => return Step::End,
            };
            let next = e.next(self.end);
            match e.id {
                CLUSTER | SEGMENT => {
                    self.pos = e.at; // 안으로 (크기를 몰라도 됨)
                    continue;
                }
                TIMESTAMP => {
                    let mut b = [0u8; 8];
                    let n = e.len.min(8) as usize;
                    if !rd.read(e.at, &mut b[..n]) {
                        return Step::Wait;
                    }
                    self.cluster = b[..n].iter().fold(0, |v, &c| v << 8 | u64::from(c));
                }
                SIMPLEBLOCK => {
                    if self.block(rd, e.at, next, None).is_none() {
                        return Step::Wait;
                    }
                }
                BLOCKGROUP => {
                    let (mut q, mut blk, mut key) = (e.at, None, true);
                    loop {
                        match element(rd, q, next) {
                            Got::El(c) => {
                                if c.id == BLOCK {
                                    blk = Some((c.at, c.next(next)));
                                } else if c.id == REFBLOCK {
                                    key = false;
                                }
                                q = c.next(next);
                            }
                            Got::Wait => return Step::Wait,
                            Got::End => break,
                        }
                    }
                    if let Some((a, s)) = blk
                        && self.block(rd, a, s, Some(key)).is_none()
                    {
                        return Step::Wait;
                    }
                }
                _ => {
                    if e.len == UNKNOWN {
                        return Step::End;
                    }
                }
            }
            self.pos = next;
        }
        Step::Wait
    }
}

/// `t_ms` 이하에서 가장 늦게 시작하는 Cluster 위치 (못 찾으면 첫 Cluster). 읽기가 아직 안 왔으면 `None` — 다시 부름
pub fn seek(rd: &mut dyn Mp4Read, size: u32, h: &Head, t_ms: u32) -> Option<u32> {
    let mut w = Watch { inner: rd, failed: false };
    let at = find(&mut w, size, h, t_ms);
    if w.failed { None } else { Some(at) }
}

/// 읽기가 한 번이라도 안 됐는지 지켜봄
struct Watch<'a> {
    inner: &'a mut dyn Mp4Read,
    failed: bool,
}

impl Mp4Read for Watch<'_> {
    fn read(&mut self, off: u32, buf: &mut [u8]) -> bool {
        let ok = self.inner.read(off, buf);
        self.failed |= !ok;
        ok
    }
}

fn find(rd: &mut dyn Mp4Read, size: u32, h: &Head, t_ms: u32) -> u32 {
    let mut best = h.first;
    if t_ms == 0 {
        return best;
    }
    if h.cues != 0
        && let Got::El(c) = element(rd, h.cues, size)
        && c.id == CUES
    {
        let (mut p, end) = (c.at, c.next(size));
        while let Some(cp) = child(rd, &mut p, end) {
            if cp.id != CUEPOINT {
                continue;
            }
            let (mut q, stop) = (cp.at, cp.next(end));
            let (mut time, mut at, mut ours) = (0u32, 0u64, false);
            while let Some(x) = child(rd, &mut q, stop) {
                match x.id {
                    CUETIME => time = ms_of(uint(rd, x), h.scale),
                    CUETRACKPOS => {
                        let (mut r, rstop) = (x.at, x.next(stop));
                        let (mut tn, mut pos) = (0u64, 0u64);
                        while let Some(y) = child(rd, &mut r, rstop) {
                            match y.id {
                                CUETRACK => tn = uint(rd, y),
                                CUECLUSTER => pos = uint(rd, y),
                                _ => {}
                            }
                        }
                        if tn == u64::from(h.video.num) {
                            at = pos;
                            ours = true;
                        }
                    }
                    _ => {}
                }
            }
            if time > t_ms {
                break;
            }
            if ours && at < u64::from(size - h.seg) {
                best = h.seg + at as u32;
            }
        }
        return best;
    }
    // Cues 없음: Cluster 를 통째로 건너뛰며 시각만 봄
    let mut p = h.first;
    while let Got::El(e) = element(rd, p, size) {
        if e.id == CLUSTER {
            let mut q = e.at;
            let stop = e.next(size);
            let mut t = None;
            for _ in 0..8 {
                let Some(c) = child(rd, &mut q, stop) else { break };
                if c.id == TIMESTAMP {
                    t = Some(ms_of(uint(rd, c), h.scale));
                    break;
                }
            }
            match t {
                Some(t) if t <= t_ms => best = p,
                _ => break,
            }
        }
        if e.len == UNKNOWN {
            break;
        }
        p = e.next(size);
    }
    best
}


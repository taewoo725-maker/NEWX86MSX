// made in Kim.T.W. 수정일 : 2026-12-30
//! MP4·MOV 의 소리 재생 (9.0.23 `mp4play.c` 의 소리 쪽 — `mp4p_audio_open/next/seek`): MOV 의 PCM(sowt·twos·raw·in24·in32)·ALAC([`crate::alac`])·AAC(해독기는 [`AacDec`] 로 부름).
//! 조각 표(위치·크기)를 만들고 패킷을 차례로 읽어 16비트 소리로 돌려준다. AVI 의 PCM 소리(9.0.23 `avi_audio_*`)와 AC3([`crate::ac3`])도 여기서 한다.

#![allow(clippy::needless_range_loop)] // 9.0.23 C 의 반복 모양을 그대로 따름

use crate::ac3::{self, Ac3};
use crate::alac::Alac;
use crate::mkv;
use crate::mp4info::{Mp4Info, Mp4Read};
use crate::mp4play::Seq;

/// 소리 패킷 최대 크기·PCM 조각 최대 바이트 (9.0.23 `MP4A_MAXSMP`)
pub const MAXSMP: usize = 16384;

/// AAC 해독기 (faad2 와 같은 부름 틀)
pub trait AacDec {
    /// 오디오 특정 설정(`AudioSpecificConfig`)으로 연다. 돌려줌 = (샘플율, 채널 수), 실패 `None`
    fn open(&mut self, asc: &[u8]) -> Option<(u32, u8)>;
    /// 프레임 하나를 해독. 성공이면 (프레임 수 × 채널 수 = 샘플 수, 채널 수, 샘플율). 결과 소리는 [`AacDec::pcm`]
    fn decode(&mut self, data: &[u8]) -> Option<(u32, u8, u32)>;
    /// 마지막으로 해독한 소리 (16비트 교차 배치)
    fn pcm(&self) -> &[i16];
    fn close(&mut self);
}

impl<T: AacDec + ?Sized> AacDec for &mut T {
    fn open(&mut self, asc: &[u8]) -> Option<(u32, u8)> {
        (**self).open(asc)
    }
    fn decode(&mut self, data: &[u8]) -> Option<(u32, u8, u32)> {
        (**self).decode(data)
    }
    fn pcm(&self) -> &[i16] {
        (**self).pcm()
    }
    fn close(&mut self) {
        (**self).close();
    }
}
/// 소리 작업 메모리 (호출 쪽이 빌려 줌). 표 용량 = `off.len()`
pub struct AudioBufs<'a> {
    pub off: &'a mut [u32],
    pub size: &'a mut [u32],
    /// PCM 조각마다 그 앞까지의 프레임 수
    pub cum: &'a mut [u32],
    /// 패킷 읽기 (≥ [`MAXSMP`])
    pub buf: &'a mut [u8],
    /// PCM 변환 결과 (≥ [`MAXSMP`] 개)
    pub pcm: &'a mut [i16],
    /// ALAC 해독 결과 (≥ 32768 개)
    pub alac_out: &'a mut [i16],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    None,
    /// 1 sowt, 2 twos, 3 raw, 4 in24, 5 in32
    Pcm(u8),
    Alac,
    Aac,
    /// AVI 의 PCM (9.0.23 `A.pcm`, `avi_audio_*`)
    Avi,
    /// AVI 의 AC3: 조각을 이어 붙인 자료에서 묶음을 찾아 풂 ([`Ac3Run`])
    Ac3,
}

/// AC3 를 읽는 자리. 자료는 조각 경계와 상관없이 이어져 있고, 자료의 자리(바이트)가 곧 시각이다
#[derive(Clone, Copy, Default)]
struct Ac3Run {
    /// `buf` 에 받아 둔 아직 안 푼 범위와, 그 처음이 전체 자료에서 몇 번째 바이트인지
    from: usize,
    to: usize,
    pos: u32,
    /// 1초의 바이트 수
    bps: u32,
    /// 마지막 묶음의 길이
    len: u32,
    /// 앞 묶음에 바로 이어짐 (머리를 다시 확인 안 해도 됨)
    joined: bool,
    /// 다음에 낼 표본 번호, 켜져 있으면 그 자리에 맞춰 앞을 버리거나 빈 소리를 넣음
    out: u64,
    align: bool,
}

fn be32(p: &[u8]) -> u32 {
    u32::from(p[0]) << 24 | u32::from(p[1]) << 16 | u32::from(p[2]) << 8 | u32::from(p[3])
}

fn pcm_kind(fourcc: u32) -> u8 {
    match fourcc {
        0x736F_7774 => 1,
        0x7477_6F73 => 2,
        0x7261_7720 => 3,
        0x696E_3234 => 4,
        0x696E_3332 => 5,
        _ => 0,
    }
}

fn pcm_bytes_per_sample(k: u8) -> u32 {
    match k {
        3 => 1,
        4 => 3,
        5 => 4,
        _ => 2,
    }
}

/// 한 소리 재생기 (9.0.23 의 `A`)
pub struct Audio<'a, A: AacDec> {
    b: AudioBufs<'a>,
    alac: &'a mut Alac,
    aac: A,
    kind: Kind,
    open: bool,
    n: u32,
    cur: u32,
    delta: u32,
    ts: u32,
    rate: u32,
    frames: u32,
    ch: u32,
    prime: bool,
    bf: u32,
    /// AVI: 지금 조각 번호·그 안의 바이트 위치, 표본 비트 수
    pi: u32,
    po: u32,
    bits: u32,
    /// MKV: 블록을 걸어가는 자리 (`None` 이면 MKV 아님). 표는 256 개씩의 창이고 `cum` 에는 시각(ms)
    mkv: Option<mkv::Walker>,
    mkv_head: mkv::Head,
    /// MKV 탐색: 소리 읽기는 `rd` 가 없어 다음 [`Audio::next`] 에서 옮김
    mkv_seek: Option<u32>,
    ac3: Option<&'a mut Ac3>,
    a3: Ac3Run,
}

impl<'a, A: AacDec> Audio<'a, A> {
    pub fn new(b: AudioBufs<'a>, alac: &'a mut Alac, aac: A) -> Self {
        Self { b, alac, aac, kind: Kind::None, open: false, n: 0, cur: 0, delta: 0, ts: 0, rate: 0, frames: 0, ch: 0, prime: false, bf: 0, pi: 0, po: 0, bits: 0, mkv: None, mkv_head: mkv::Head::default(), mkv_seek: None, ac3: None, a3: Ac3Run::default() }
    }

    /// AVI 의 AC3 소리도 풀 수 있게 해독기를 줌 (안 주면 그런 파일은 소리 없음)
    pub fn with_ac3(mut self, dec: &'a mut Ac3) -> Self {
        self.ac3 = Some(dec);
        self
    }

    /// 해독한 프레임 수 (진단)
    pub fn frames(&self) -> u32 {
        self.frames
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn close(&mut self) {
        if self.kind == Kind::Alac {
            self.alac.close();
        }
        if self.kind == Kind::Aac {
            self.aac.close();
        }
        self.kind = Kind::None;
        self.open = false;
        self.mkv = None;
        self.mkv_seek = None;
    }

    fn reset(&mut self) {
        self.close();
        self.n = 0;
        self.cur = 0;
        self.delta = 0;
        self.ts = 0;
        self.rate = 0;
        self.frames = 0;
        self.ch = 0;
        self.prime = false;
        self.bf = 0;
        self.pi = 0;
        self.po = 0;
        self.bits = 0;
    }

    fn rdb(rd: &mut dyn Mp4Read, fsize: u32, off: u32, buf: &mut [u8]) -> bool {
        off <= fsize && buf.len() as u32 <= fsize - off && rd.read(off, buf)
    }

    /// 소리 열기 (9.0.23 `mp4p_audio_open`, 영상은 이미 열려 있어야 함). `true` = 소리를 낼 수 있음
    pub fn open(&mut self, rd: &mut dyn Mp4Read, mi: &Mp4Info, fsize: u32) -> bool {
        self.reset();
        if mi.avi != 0 {
            return self.avi_open(rd, fsize);
        }
        if mi.mkv != 0 {
            return self.mkv_open(rd, fsize);
        }
        if mi.has_audio != 0 && pcm_kind(mi.acodec) != 0 {
            return self.pcm_open(rd, mi, fsize);
        }
        if mi.has_audio != 0 && mi.acodec == 0x616C_6163 {
            return self.alac_open(rd, mi, fsize);
        }
        if mi.has_audio == 0 || mi.acodec != 0x6D70_3461 || mi.aac_obj != 0x40 || mi.ta_asc == 0 || mi.ta_asc_len < 2 {
            return false;
        }
        if mi.ta_asc_len > 32 {
            return false;
        }
        let mut asc = [0u8; 32];
        let len = mi.ta_asc_len as usize;
        if !Self::rdb(rd, fsize, mi.ta_asc, &mut asc[..len]) {
            return false;
        }
        let aot = asc[0] >> 3;
        if aot != 2 && aot != 5 && aot != 29 {
            return false;
        }
        const SFI_HZ: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
        let sfi = (((asc[0] & 7) << 1) | (asc[1] >> 7)) as usize;
        if self.build_atables(rd, mi, fsize) < 0 {
            self.reset();
            return false;
        }
        let Some((hz, ch)) = self.aac.open(&asc[..len]) else {
            self.reset();
            return false;
        };
        if !(8000..=96000).contains(&hz) || !(1..=8).contains(&ch) {
            self.aac.close();
            self.reset();
            return false;
        }
        self.kind = Kind::Aac;
        self.rate = hz;
        self.ch = u32::from(ch);
        self.ts = mi.a_timescale;
        let core = if sfi < 13 { SFI_HZ[sfi] } else { self.rate };
        self.delta = if core != 0 { (1024u64 * u64::from(self.ts) / u64::from(core)) as u32 } else { 1024 };
        if self.delta == 0 {
            self.delta = 1024;
        }
        self.open = true;
        self.cur = 0;
        self.prime = false;
        true
    }

    /// 덩어리·묶음 표로 패킷 위치를 채움 (9.0.23 `build_atables`): 성공 0
    fn build_atables(&mut self, rd: &mut dyn Mp4Read, m: &Mp4Info, fsize: u32) -> i32 {
        if m.ta_stsz == 0 || m.ta_stsc == 0 || (m.ta_stco == 0 && m.ta_co64 == 0) || m.a_timescale == 0 {
            return -1;
        }
        let mut h = [0u8; 12];
        if !Self::rdb(rd, fsize, m.ta_stsz, &mut h) {
            return -1;
        }
        let (fixed, n) = (be32(&h[4..]), be32(&h[8..]));
        if n == 0 || n as usize > self.b.off.len() {
            return -1;
        }
        if fixed != 0 {
            if fixed as usize > MAXSMP {
                return -1;
            }
            for i in 0..n as usize {
                self.b.size[i] = fixed;
            }
        } else {
            let mut q = Seq::new(m.ta_stsz + 12, n, 4);
            for i in 0..n as usize {
                let Some(e) = q.next(rd, fsize) else { return -1 };
                self.b.size[i] = be32(&q.b[e..]);
            }
        }
        let is64 = m.ta_co64 != 0;
        let cbase = if is64 { m.ta_co64 } else { m.ta_stco };
        let mut h4 = [0u8; 4];
        if !Self::rdb(rd, fsize, cbase.wrapping_add(4), &mut h4) {
            return -1;
        }
        let nchunk = be32(&h4);
        if !Self::rdb(rd, fsize, m.ta_stsc.wrapping_add(4), &mut h4) {
            return -1;
        }
        let nruns = be32(&h4);
        if nchunk == 0 || nruns == 0 {
            return -1;
        }
        let mut cq = Seq::new(cbase + 8, nchunk, if is64 { 8 } else { 4 });
        let mut rq = Seq::new(m.ta_stsc + 8, nruns, 12);
        let Some(r) = rq.next(rd, fsize) else { return -1 };
        let mut spc = be32(&rq.b[r + 4..]);
        let (mut nfirst, mut nspc, mut s) = (0xFFFF_FFFFu32, 0u32, 0u32);
        if rq.idx < rq.cnt {
            let Some(r2) = rq.next(rd, fsize) else { return -1 };
            nfirst = be32(&rq.b[r2..]);
            nspc = be32(&rq.b[r2 + 4..]);
        }
        let mut c = 1u32;
        while c <= nchunk && s < n {
            while c >= nfirst {
                spc = nspc;
                if rq.idx < rq.cnt {
                    let Some(r3) = rq.next(rd, fsize) else { return -1 };
                    nfirst = be32(&rq.b[r3..]);
                    nspc = be32(&rq.b[r3 + 4..]);
                } else {
                    nfirst = 0xFFFF_FFFF;
                }
            }
            let Some(e) = cq.next(rd, fsize) else { return -1 };
            let mut o = if is64 {
                if be32(&cq.b[e..]) != 0 { 0xFFFF_FFFF } else { be32(&cq.b[e + 4..]) }
            } else {
                be32(&cq.b[e..])
            };
            if o == 0xFFFF_FFFF {
                return -1;
            }
            let mut k = 0;
            while k < spc && s < n {
                self.b.off[s as usize] = o;
                o = o.wrapping_add(self.b.size[s as usize]);
                k += 1;
                s += 1;
            }
            c += 1;
        }
        if s < n {
            return -1;
        }
        self.n = n;
        0
    }

    // ---- PCM ----

    fn build_pcm_tables(&mut self, rd: &mut dyn Mp4Read, m: &Mp4Info, fsize: u32) -> i32 {
        if m.ta_stsz == 0 || m.ta_stsc == 0 || (m.ta_stco == 0 && m.ta_co64 == 0) {
            return -1;
        }
        let mut h = [0u8; 12];
        if !Self::rdb(rd, fsize, m.ta_stsz, &mut h) {
            return -1;
        }
        let fsz = be32(&h[4..]);
        if fsz != self.bf {
            return -1;
        }
        let is64 = m.ta_co64 != 0;
        let cbase = if is64 { m.ta_co64 } else { m.ta_stco };
        let mut h4 = [0u8; 4];
        if !Self::rdb(rd, fsize, cbase.wrapping_add(4), &mut h4) {
            return -1;
        }
        let nchunk = be32(&h4);
        if !Self::rdb(rd, fsize, m.ta_stsc.wrapping_add(4), &mut h4) {
            return -1;
        }
        let nruns = be32(&h4);
        if nchunk == 0 || nruns == 0 {
            return -1;
        }
        let mut cq = Seq::new(cbase + 8, nchunk, if is64 { 8 } else { 4 });
        let mut rq = Seq::new(m.ta_stsc + 8, nruns, 12);
        let Some(r) = rq.next(rd, fsize) else { return -1 };
        let mut spc = be32(&rq.b[r + 4..]);
        let (mut nfirst, mut nspc, mut n, mut frames) = (0xFFFF_FFFFu32, 0u32, 0u32, 0u32);
        let maxf = MAXSMP as u32 / self.bf;
        if rq.idx < rq.cnt {
            let Some(r2) = rq.next(rd, fsize) else { return -1 };
            nfirst = be32(&rq.b[r2..]);
            nspc = be32(&rq.b[r2 + 4..]);
        }
        for c in 1..=nchunk {
            while c >= nfirst {
                spc = nspc;
                if rq.idx < rq.cnt {
                    let Some(r3) = rq.next(rd, fsize) else { return -1 };
                    nfirst = be32(&rq.b[r3..]);
                    nspc = be32(&rq.b[r3 + 4..]);
                } else {
                    nfirst = 0xFFFF_FFFF;
                }
            }
            let Some(e) = cq.next(rd, fsize) else { return -1 };
            let mut o = if is64 {
                if be32(&cq.b[e..]) != 0 { 0xFFFF_FFFF } else { be32(&cq.b[e + 4..]) }
            } else {
                be32(&cq.b[e..])
            };
            if o == 0xFFFF_FFFF {
                return -1;
            }
            let mut left = spc;
            while left > 0 {
                let f = left.min(maxf);
                if n as usize >= self.b.off.len() || n as usize >= self.b.cum.len() {
                    return -1;
                }
                self.b.off[n as usize] = o;
                self.b.size[n as usize] = f * self.bf;
                self.b.cum[n as usize] = frames;
                n += 1;
                o = o.wrapping_add(f * self.bf);
                frames += f;
                left -= f;
            }
        }
        if n == 0 {
            return -1;
        }
        self.n = n;
        self.frames = 0;
        0
    }

    fn pcm_open(&mut self, rd: &mut dyn Mp4Read, mi: &Mp4Info, fsize: u32) -> bool {
        let k = pcm_kind(mi.acodec);
        if k == 0 || mi.channels < 1 || mi.channels > 2 || mi.rate < 8000 || mi.rate > 65535 {
            return false;
        }
        self.kind = Kind::Pcm(k);
        self.ch = u32::from(mi.channels);
        self.rate = mi.rate;
        self.bf = self.ch * pcm_bytes_per_sample(k);
        if self.build_pcm_tables(rd, mi, fsize) < 0 {
            self.reset();
            return false;
        }
        self.open = true;
        self.cur = 0;
        true
    }

    // ---- AVI (PCM·AC3) ----

    /// AVI 소리 열기 (9.0.23 `avi_audio_open`). 9.0.23 은 영상을 열 때 만들어 둔 소리 조각 표를 쓰지만 여기서는 같은 파일을 다시 읽어 소리 표만 채운다 (결과 같음)
    fn avi_open(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> bool {
        let mut ai = crate::avi::AviInfo::default();
        let tabs = crate::avi::AviTabs { voff: &mut [], vsize: &mut [], vkey: &mut [], aoff: &mut *self.b.off, asize: &mut *self.b.size };
        if crate::avi::parse(rd, fsize, &mut ai, Some(tabs)) != crate::mp4info::MP4E_NONE {
            return false;
        }
        let ac3 = ai.has_audio != 0 && ai.atag == 0x2000 && self.ac3.is_some() && ai.abps != 0 && (8000..=48000).contains(&ai.arate) && ai.na != 0 && ai.na as usize <= self.b.cum.len();
        if !ac3 && (ai.has_audio == 0 || ai.atag != 1 || (ai.abits != 8 && ai.abits != 16) || ai.ach < 1 || ai.ach > 2 || ai.arate < 4000 || ai.arate > 96000 || ai.na == 0 || ai.na as usize > self.b.cum.len()) {
            return false;
        }
        self.kind = if ac3 { Kind::Ac3 } else { Kind::Avi };
        self.bits = ai.abits as u32;
        self.ch = if ac3 { 2 } else { ai.ach as u32 };
        self.rate = ai.arate;
        self.bf = self.ch * (self.bits / 8);
        self.n = ai.na;
        let mut cum = 0u32;
        for i in 0..self.n as usize {
            self.b.cum[i] = cum;
            cum = cum.wrapping_add(self.b.size[i]);
        }
        self.open = true;
        self.cur = 0;
        self.pi = 0;
        self.po = 0;
        self.a3.bps = ai.abps;
        self.a3.len = ac3::MAX_FRAME as u32;
        if ac3 {
            self.ac3_goto(0);
        }
        true
    }

    /// 표본 번호 `want` 부터 내게 자리를 옮김: 두 묶음 앞에서 시작해 겹치는 소리를 덥힘
    fn ac3_goto(&mut self, want: u64) {
        let byte = want * u64::from(self.a3.bps) / u64::from(self.rate.max(1));
        let at = u32::try_from(byte).unwrap_or(u32::MAX).saturating_sub(2 * self.a3.len);
        let cum = &self.b.cum[..self.n as usize];
        let i = cum.partition_point(|&c| c <= at).saturating_sub(1);
        self.pi = i as u32;
        self.po = at - cum[i];
        self.a3 = Ac3Run { pos: at, bps: self.a3.bps, len: self.a3.len, out: want, align: true, ..Ac3Run::default() };
        if let Some(d) = &mut self.ac3 {
            d.reset();
        }
    }

    /// 더 받아야 하면 파일의 (위치, 길이). 받은 것은 `buf[a3.to..]` 에 놓고 [`Audio::ac3_got`]
    /// `ahead` = 미리 받기 ([`Audio::ready`]): 자리를 맞추는 동안은 버릴 묶음까지 한 번에. 풀 때는 한 묶음만 봐야 버릴 때마다 USB 를 기다리지 않음
    fn ac3_need(&mut self, ahead: bool) -> Option<(u32, usize)> {
        let enough = if ahead && self.a3.align { 4 * ac3::MAX_FRAME } else { ac3::MAX_FRAME + 8 };
        if self.a3.to - self.a3.from >= enough {
            return None;
        }
        while self.pi < self.n && self.po >= self.b.size[self.pi as usize] {
            self.pi += 1;
            self.po = 0;
        }
        if self.pi >= self.n {
            return None;
        }
        self.b.buf.copy_within(self.a3.from..self.a3.to, 0);
        self.a3.to -= self.a3.from;
        self.a3.from = 0;
        let i = self.pi as usize;
        let len = (self.b.size[i] - self.po).min((self.b.buf.len() - self.a3.to) as u32);
        Some((self.b.off[i].wrapping_add(self.po), len as usize))
    }

    fn ac3_got(&mut self, len: usize) {
        self.a3.to += len;
        self.po += len as u32;
    }

    /// 다음 AC3 묶음: 낼 소리의 범위 (`pcm` 안, 좌우 두 개씩)
    fn ac3_next(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> Option<core::ops::Range<usize>> {
        loop {
            while let Some((off, len)) = self.ac3_need(false) {
                let to = self.a3.to;
                if Self::rdb(rd, fsize, off, &mut self.b.buf[to..to + len]) {
                    self.ac3_got(len);
                } else {
                    // 못 읽은 조각은 버리고 시각을 다시 맞춤
                    self.pi += 1;
                    self.po = 0;
                    let pos = if self.pi < self.n { self.b.cum[self.pi as usize] } else { u32::MAX };
                    self.a3 = Ac3Run { from: 0, to: 0, pos, joined: false, align: true, ..self.a3 };
                }
            }
            let d = &self.b.buf[self.a3.from..self.a3.to];
            if d.len() < 8 {
                return None;
            }
            let good = ac3::sync(d).filter(|h| self.a3.joined || d.len() < h.len + 7 || ac3::sync(&d[h.len..]).is_some());
            let Some(h) = good else {
                self.a3.from += 1;
                self.a3.pos += 1;
                self.a3.joined = false;
                continue;
            };
            if d.len() < h.len {
                return None;
            }
            let pcm = &mut self.b.pcm[..];
            self.ac3.as_mut()?.decode(&d[..h.len], pcm);
            let at = u64::from(self.a3.pos) * u64::from(self.rate) / u64::from(self.a3.bps);
            self.a3.from += h.len;
            self.a3.pos += h.len as u32;
            self.a3.len = h.len as u32;
            self.a3.joined = true;
            let n = ac3::SAMPLES as u64;
            let mut r = 0..2 * ac3::SAMPLES;
            if self.a3.align {
                let want = self.a3.out;
                if at + n <= want {
                    continue;
                }
                self.a3.align = false;
                if at < want {
                    r.start = 2 * (want - at) as usize;
                } else {
                    let gap = (2 * (at - want)).min((pcm.len() - r.end) as u64) as usize & !1;
                    pcm.copy_within(r.clone(), gap);
                    pcm[..gap].fill(0);
                    r.end += gap;
                }
            }
            self.a3.out += (r.len() / 2) as u64;
            self.frames += 1;
            return Some(r);
        }
    }

    // ---- ALAC ----

    fn alac_open(&mut self, rd: &mut dyn Mp4Read, mi: &Mp4Info, fsize: u32) -> bool {
        let mut ck = [0u8; 24];
        if mi.ta_asc_len != 24 || !Self::rdb(rd, fsize, mi.ta_asc, &mut ck) {
            return false;
        }
        let Some((fl, hz, ch, _bits)) = self.alac.open(&ck) else { return false };
        if self.build_atables(rd, mi, fsize) < 0 {
            self.alac.close();
            return false;
        }
        self.kind = Kind::Alac;
        self.ch = ch;
        self.rate = hz;
        self.ts = mi.a_timescale;
        self.delta = (u64::from(fl) * u64::from(self.ts) / u64::from(hz)) as u32;
        if self.delta == 0 {
            self.delta = fl;
        }
        self.open = true;
        self.cur = 0;
        self.frames = 0;
        true
    }

    // ---- MKV (AAC, PCM 16비트) ----

    fn mkv_open(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> bool {
        let Some(h) = mkv::head(rd, fsize) else { return false };
        let a = h.audio;
        if a.num == 0 {
            return false;
        }
        match &a.codec.to_be_bytes() {
            b"mp4a" => {
                let mut asc = [0u8; 32];
                let len = a.cp_len as usize;
                if !(2..=32).contains(&len) || !Self::rdb(rd, fsize, a.cp, &mut asc[..len]) {
                    return false;
                }
                let aot = asc[0] >> 3;
                if aot != 2 && aot != 5 && aot != 29 {
                    return false;
                }
                let Some((hz, ch)) = self.aac.open(&asc[..len]) else { return false };
                if !(8000..=96000).contains(&hz) || !(1..=8).contains(&ch) {
                    self.aac.close();
                    return false;
                }
                self.kind = Kind::Aac;
                self.rate = hz;
                self.ch = u32::from(ch);
            }
            b"sowt" => {
                if !(1..=2).contains(&h.channels) || !(8000..=65535).contains(&h.rate) {
                    return false;
                }
                self.kind = Kind::Pcm(1);
                self.rate = h.rate;
                self.ch = h.channels;
                self.bf = self.ch * 2;
            }
            _ => return false,
        }
        self.mkv_head = h;
        self.mkv = Some(mkv::Walker::new(h.first, fsize, &a, h.scale));
        self.open = true;
        self.mkv_fill(rd, 0);
        true
    }

    /// 다음 창을 채움. `from_ms` 앞의 프레임은 버림
    fn mkv_fill(&mut self, rd: &mut dyn Mp4Read, from_ms: u32) {
        self.n = 0;
        self.cur = 0;
        let cap = self.b.off.len().min(self.b.size.len()).min(self.b.cum.len()).min(256);
        let pcm = matches!(self.kind, Kind::Pcm(_));
        let mut n = 0;
        let mut skipped = 0;
        while n < cap && skipped < 1 << 16 {
            let Some(w) = self.mkv.as_mut() else { break };
            let mkv::Step::Frame(f) = w.next(rd) else { break };
            if f.ms < from_ms {
                skipped += 1;
                continue;
            }
            if f.size == 0 || f.size as usize > MAXSMP {
                // PCM 큰 덩어리는 잘라 넣음
                if !pcm || f.size == 0 {
                    continue;
                }
                let step = MAXSMP as u32 / self.bf * self.bf;
                let mut at = 0;
                while at < f.size && n < cap {
                    self.b.off[n] = f.off + at;
                    self.b.size[n] = (f.size - at).min(step);
                    self.b.cum[n] = f.ms;
                    at += step;
                    n += 1;
                }
                continue;
            }
            self.b.off[n] = f.off;
            self.b.size[n] = if pcm { f.size / self.bf * self.bf } else { f.size };
            self.b.cum[n] = f.ms;
            n += 1;
            // 한 번에 0.5 초 어치만: 파일을 걷는 읽기는 기다리므로, 5 초 어치를 몰아 걸으면 그 프레임이 길어져 소리까지 끊겼음
            if f.ms.saturating_sub(self.b.cum[0]) >= 500 {
                break;
            }
        }
        self.n = n as u32;
    }

    /// 창이 비었거나 탐색을 미뤄 두었으면 채움
    fn mkv_more(&mut self, rd: &mut dyn Mp4Read, fsize: u32) {
        if self.mkv.is_none() {
            return;
        }
        if let Some(t) = self.mkv_seek.take() {
            let at = mkv::seek(rd, fsize, &self.mkv_head, t).unwrap_or(self.mkv_head.first);
            self.mkv = Some(mkv::Walker::new(at, fsize, &self.mkv_head.audio, self.mkv_head.scale));
            // 첫 덩어리는 해독기 덥히기로 버리므로 조금 앞에서
            self.prime = self.kind == Kind::Aac && t != 0;
            self.mkv_fill(rd, if self.prime { t.saturating_sub(30) } else { t });
        } else if self.cur >= self.n {
            self.mkv_fill(rd, 0);
        }
    }

    /// [`Audio::next`] 가 읽을 자료가 와 있는가 (기다리지 않는 읽기로 물음). 읽을 것이 없으면 `true`
    pub fn ready(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> bool {
        if !self.open {
            return true;
        }
        self.mkv_more(rd, fsize);
        if self.kind == Kind::Ac3 {
            while let Some((off, len)) = self.ac3_need(true) {
                if off > fsize || len as u32 > fsize - off {
                    return true;
                }
                let to = self.a3.to;
                match rd.read_nb(off, &mut self.b.buf[to..to + len]) {
                    None => return false,
                    Some(false) => return true,
                    Some(true) => self.ac3_got(len),
                }
            }
            return true;
        }
        let (off, len) = match self.kind {
            Kind::Pcm(_) | Kind::Alac | Kind::Aac if self.cur < self.n => (self.b.off[self.cur as usize], self.b.size[self.cur as usize]),
            Kind::Avi if self.pi < self.n => {
                let (i, frame) = (self.pi as usize, self.bf.max(1));
                let fr = (self.b.size[i].saturating_sub(self.po) / frame).min(4096);
                (self.b.off[i].wrapping_add(self.po), fr * frame)
            }
            _ => return true,
        };
        // AAC 는 자리를 옮긴 뒤(덥히기)와 연 뒤 맨 처음에 덩어리 하나를 소리 없이 넘기고 다음 것까지 이어 읽음
        if self.kind == Kind::Aac {
            let skip = u32::from(self.prime) + u32::from(self.frames == 0);
            for i in self.cur + 1..(self.cur + 1 + skip).min(self.n) {
                let (o, l) = (self.b.off[i as usize], self.b.size[i as usize] as usize);
                if l != 0 && l <= self.b.buf.len() && o <= fsize && l as u32 <= fsize - o && rd.read_nb(o, &mut self.b.buf[..l]).is_none() {
                    return false;
                }
            }
        }
        let len = len as usize;
        if len == 0 || len > self.b.buf.len() || off > fsize || len as u32 > fsize - off {
            return true; // 못 쓰는 덩어리 — `next` 가 건너뜀
        }
        rd.read_nb(off, &mut self.b.buf[..len]).is_some()
    }

    /// 다음 소리 덩어리: (소리 16비트 교차 배치, 프레임 수, 채널 수, 샘플율). 끝이면 `None` (9.0.23 `mp4p_audio_next`)
    pub fn next(&mut self, rd: &mut dyn Mp4Read, fsize: u32) -> Option<(&[i16], u32, u32, u32)> {
        if !self.open {
            return None;
        }
        self.mkv_more(rd, fsize);
        match self.kind {
            Kind::Pcm(k) => {
                while self.cur < self.n {
                    let i = self.cur as usize;
                    self.cur += 1;
                    let sz = self.b.size[i];
                    if !Self::rdb(rd, fsize, self.b.off[i], &mut self.b.buf[..sz as usize]) {
                        continue;
                    }
                    let ns = (sz / pcm_bytes_per_sample(k)) as usize;
                    let a = &*self.b.buf;
                    for j in 0..ns {
                        self.b.pcm[j] = match k {
                            1 => (u16::from(a[2 * j]) | u16::from(a[2 * j + 1]) << 8) as i16,
                            2 => (u16::from(a[2 * j]) << 8 | u16::from(a[2 * j + 1])) as i16,
                            3 => ((i32::from(a[j]) - 128) << 8) as i16,
                            4 => (u16::from(a[3 * j]) << 8 | u16::from(a[3 * j + 1])) as i16,
                            _ => (u16::from(a[4 * j]) << 8 | u16::from(a[4 * j + 1])) as i16,
                        };
                    }
                    self.frames += 1;
                    return Some((&self.b.pcm[..ns], sz / self.bf, self.ch, self.rate));
                }
                None
            }
            Kind::Alac => {
                let mut tries = 0;
                while tries < 8 && self.cur < self.n {
                    tries += 1;
                    let i = self.cur as usize;
                    self.cur += 1;
                    let sz = self.b.size[i];
                    if sz == 0 || sz as usize > MAXSMP || !Self::rdb(rd, fsize, self.b.off[i], &mut self.b.buf[..sz as usize]) {
                        continue;
                    }
                    let n = self.alac.decode(&self.b.buf[..sz as usize], self.b.alac_out);
                    if n <= 0 {
                        continue;
                    }
                    self.frames += 1;
                    let ns = n as usize * self.ch as usize;
                    return Some((&self.b.alac_out[..ns], n as u32, self.ch, self.rate));
                }
                None
            }
            Kind::Aac => {
                let mut tries = 0;
                while tries < 8 && self.cur < self.n {
                    tries += 1;
                    let i = self.cur as usize;
                    self.cur += 1;
                    let sz = self.b.size[i];
                    if sz == 0 || sz as usize > MAXSMP || !Self::rdb(rd, fsize, self.b.off[i], &mut self.b.buf[..sz as usize]) {
                        continue;
                    }
                    let Some((samples, ch, hz)) = self.aac.decode(&self.b.buf[..sz as usize]) else { continue };
                    if samples == 0 || ch == 0 {
                        continue;
                    }
                    if self.prime {
                        self.prime = false;
                        continue;
                    }
                    self.frames += 1;
                    let n = samples as usize;
                    return Some((&self.aac.pcm()[..n], samples / u32::from(ch), u32::from(ch), hz));
                }
                None
            }
            Kind::Avi => {
                while self.pi < self.n {
                    let i = self.pi as usize;
                    let sz = self.b.size[i];
                    if self.po >= sz {
                        self.pi += 1;
                        self.po = 0;
                        continue;
                    }
                    let mut fr = (sz - self.po) / self.bf;
                    if fr == 0 {
                        self.pi += 1;
                        self.po = 0;
                        continue;
                    }
                    if fr > 4096 {
                        fr = 4096;
                    }
                    let nb = fr * self.bf;
                    if !Self::rdb(rd, fsize, self.b.off[i].wrapping_add(self.po), &mut self.b.buf[..nb as usize]) {
                        self.pi += 1;
                        self.po = 0;
                        continue;
                    }
                    self.po += nb;
                    let ns = (fr * self.ch) as usize;
                    let a = &*self.b.buf;
                    for k in 0..ns {
                        self.b.pcm[k] = if self.bits == 16 { (u16::from(a[2 * k]) | u16::from(a[2 * k + 1]) << 8) as i16 } else { ((i32::from(a[k]) - 128) << 8) as i16 };
                    }
                    self.frames += 1;
                    return Some((&self.b.pcm[..ns], fr, self.ch, self.rate));
                }
                None
            }
            Kind::Ac3 => {
                let r = self.ac3_next(rd, fsize)?;
                let n = (r.len() / 2) as u32;
                Some((&self.b.pcm[r], n, 2, self.rate))
            }
            Kind::None => None,
        }
    }

    /// 그 시각(ms) 이하의 프레임으로 옮기고 그 시각(ms)을 돌려줌 (9.0.23 `mp4p_audio_seek`)
    pub fn seek(&mut self, t_ms: u32) -> u32 {
        if !self.open {
            return 0;
        }
        if self.mkv.is_some() {
            self.mkv_seek = Some(t_ms);
            return t_ms;
        }
        match self.kind {
            Kind::Pcm(_) => {
                let want = u64::from(t_ms) * u64::from(self.rate) / 1000;
                let (mut lo, mut hi) = (0u32, if self.n != 0 { self.n - 1 } else { 0 });
                while lo < hi {
                    let mid = (lo + hi).div_ceil(2);
                    if u64::from(self.b.cum[mid as usize]) <= want {
                        lo = mid;
                    } else {
                        hi = mid - 1;
                    }
                }
                self.cur = lo;
                (u64::from(self.b.cum[lo as usize]) * 1000 / u64::from(self.rate)) as u32
            }
            Kind::Alac => {
                let mut i = u64::from(t_ms) * u64::from(self.ts) / 1000 / u64::from(self.delta);
                if i >= u64::from(self.n) {
                    i = if self.n != 0 { u64::from(self.n) - 1 } else { 0 };
                }
                self.cur = i as u32;
                (i * u64::from(self.delta) * 1000 / u64::from(self.ts)) as u32
            }
            Kind::Aac => {
                let mut i = u64::from(t_ms) * u64::from(self.ts) / 1000 / u64::from(self.delta);
                if i >= u64::from(self.n) {
                    i = if self.n != 0 { u64::from(self.n) - 1 } else { 0 };
                }
                if i > 0 {
                    i -= 1;
                    self.prime = true;
                }
                self.cur = i as u32;
                ((i + u64::from(self.prime)) * u64::from(self.delta) * 1000 / u64::from(self.ts)) as u32
            }
            Kind::Avi => {
                let ba = u64::from(self.bf);
                let b = u64::from(t_ms) * u64::from(self.rate) / 1000 * ba;
                let mut i = 0usize;
                while i + 1 < self.n as usize && u64::from(self.b.cum[i + 1]) <= b {
                    i += 1;
                }
                self.pi = i as u32;
                self.po = b.wrapping_sub(u64::from(self.b.cum[i])) as u32;
                self.po -= self.po % self.bf;
                if self.po > self.b.size[i] {
                    self.po = 0;
                }
                (u64::from(self.b.cum[i].wrapping_add(self.po)) / ba * 1000 / u64::from(self.rate)) as u32
            }
            Kind::Ac3 => {
                self.ac3_goto(u64::from(t_ms) * u64::from(self.rate) / 1000);
                t_ms
            }
            Kind::None => 0,
        }
    }
}


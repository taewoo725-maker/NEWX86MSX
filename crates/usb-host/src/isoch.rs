// made in Kim.T.W. 수정일 : 2026-12-19
//! 등시성(isochronous) 전송 계산 — 하드웨어를 만지지 않는다(xHCI 1.2 §4.10.3·§4.11.2.3~5·§4.14.2.1.4·§6.4.1.3).
//!
//! - [`tbc_tlbpc`]·[`frame_window`]·[`ist_frames`]·[`esit_us`]: TD 칸 값 계산
//! - [`Pacer`]: ESIT 마다 보낼 프레임 수(분수 누적 — 44.1 kHz 는 44·44·…·45, 피드백 끝점 값으로 고침)
//! - [`Pcm`]·[`Resampler`]: 셸 링(48 kHz·16비트·스테레오 i16) → 장치 형식(채널 수·subslot·표본율)
//! - [`OutStream`]: 등시성 OUT 링 — TD 채우기, 완료·놓침(Missed Service)·비움(Ring Underrun) 처리, 재생 위치
//! - [`InStream`]: 등시성 IN 링(피드백 끝점 읽기)
//!
//! 링 메모리는 [`TrbWrite`], 패킷 버퍼는 [`PacketBufs`] 로만 만지므로 PC 에서 가짜 컨트롤러로 시험한다.
//! TD 는 늘 TRB 하나(Isoch TRB, 체인 없음): 패킷 버퍼가 64 KiB 경계를 넘지 않게 놓는 것은 버퍼를 만드는 쪽 몫([`fits_64k`]).

use crate::ring::{ProducerRing, TrbWrite};
use crate::trb::{Trb, code, ctl};

/// 한 링에 올려 두는 TD 수 상한(링 256칸 안)
pub const MAX_TDS: usize = 128;
/// 한 ESIT 패킷(들)의 최대 바이트 — 고속 고대역(3 × 1024)까지
pub const MAX_PAYLOAD: usize = 3072;
/// 셸 링의 표본율(Hz)
pub const SRC_RATE: u32 = 48_000;

/// 끝점 문맥 Interval → ESIT 길이(µs) = 125 µs × 2^Interval (§6.2.3.6).
pub fn esit_us(interval: u8) -> u32 {
    125u32 << interval.min(18)
}

/// TD 패킷 수(TDPC)로 TBC·TLBPC 를 만든다(§4.11.2.3): TBC = ROUNDUP(TDPC / (MaxBurst+1)) − 1,
/// 나머지 = TDPC mod (MaxBurst+1), TLBPC = 나머지가 0 이면 MaxBurst, 아니면 나머지 − 1. 길이 0 인 TD 도 패킷 하나(0바이트 패킷).
pub fn tbc_tlbpc(packets: u32, max_burst: u8) -> (u8, u8) {
    let b = u32::from(max_burst) + 1;
    let p = packets.max(1);
    let tbc = p.div_ceil(b) - 1;
    let res = p % b;
    let tlbpc = if res == 0 { u32::from(max_burst) } else { res - 1 };
    (tbc.min(3) as u8, tlbpc as u8)
}

/// HCSPARAMS2 의 IST(비트 3:0, 표 5-11)를 1 ms 프레임 수로(§4.11.2.5: µ프레임 단위면 프레임 경계로 올림).
pub fn ist_frames(hcsparams2: u32) -> u16 {
    let ist = (hcsparams2 & 0xf) as u16;
    if ist & 8 != 0 { ist & 7 } else { (ist & 7).div_ceil(8) }
}

/// Frame ID 로 일정을 잡을 때 쓸 수 있는 창(§4.11.2.5): (시작, 끝) — 시작 = 지금 프레임 + IST + 1, 끝 = 지금 프레임 + 895, 모두 2048 로 나눈 나머지.
/// `mfindex` = 런타임 레지스터 MFINDEX(비트 13:3 이 프레임 번호).
pub fn frame_window(mfindex: u32, ist_frames: u16) -> (u16, u16) {
    let fi = ((mfindex >> 3) & 0x7ff) as u16;
    ((fi + ist_frames + 1) & 0x7ff, (fi + 895) & 0x7ff)
}

/// 장치 주소 `dev` 에서 `len` 바이트가 64 KiB 경계를 넘지 않는가(TRB 하나의 버퍼 규칙, §6.4.1).
pub fn fits_64k(dev: u64, len: usize) -> bool {
    len == 0 || (dev >> 16) == ((dev + len as u64 - 1) >> 16)
}

/// ESIT 마다 보낼 프레임 수. 값은 16.16 고정소수(프레임/ESIT).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pacer {
    nominal: u64,
    cur: u64,
    acc: u64,
    max_frames: u32,
    esit_us: u32,
    /// 받아들인 피드백 값 수 · 범위를 벗어나 버린 값 수
    pub fb_ok: u32,
    pub fb_bad: u32,
}

impl Pacer {
    /// 표본율 `rate`, ESIT `esit_us`, 한 ESIT 상한 `max_frames`(최대 패킷 ÷ 프레임 바이트).
    pub fn new(rate: u32, esit_us: u32, max_frames: u32) -> Self {
        // 반올림 — 44.1 kHz 1 ms = 44.1 프레임이 44.09999 로 버려져 10 ms 에 440 이 되지 않게
        let nominal = (u64::from(rate) * u64::from(esit_us) * 65536 + 500_000) / 1_000_000;
        Self { nominal, cur: nominal, acc: 0, max_frames, esit_us, fb_ok: 0, fb_bad: 0 }
    }

    /// 지금 값(16.16 프레임/ESIT).
    pub fn per_esit_q16(&self) -> u64 {
        self.cur
    }

    /// 다음 ESIT 에 보낼 프레임 수.
    pub fn next_frames(&mut self) -> u32 {
        self.acc += self.cur;
        let n = (self.acc >> 16) as u32;
        self.acc &= 0xffff;
        n.min(self.max_frames)
    }

    /// 누적 분수를 버린다(스트림을 다시 시작할 때).
    pub fn reset(&mut self) {
        self.acc = 0;
    }

    fn accept(&mut self, v: u64) -> bool {
        let tol = self.nominal / 8;
        if v + tol >= self.nominal && v <= self.nominal + tol && v != 0 {
            self.cur = v;
            self.fb_ok += 1;
            true
        } else {
            false
        }
    }

    /// 피드백 끝점이 보낸 값(Ff)으로 프레임 수를 고친다. 전속은 10.14 형식 3바이트(프레임당 표본 수, UAC1 §3.7.2.2 p.32),
    /// 고속은 16.16 형식 4바이트(µ프레임당 — UAC2 §3.16.2.2 이 가리키는 USB 2.0 §5.12.4.2). 형식을 잘못 보내는 장치가 있어
    /// 반대 형식도 시험해 보고, 명목값 ±1/8 안에 드는 것만 받는다(둘 다 아니면 버리고 `fb_bad`). 받았으면 `true`.
    pub fn feedback(&mut self, raw: &[u8], high_speed: bool) -> bool {
        let le = |n: usize| raw.iter().take(n).enumerate().fold(0u64, |a, (i, &b)| a | (u64::from(b) << (8 * i)));
        let e = u64::from(self.esit_us);
        // 10.14 (프레임 = 1000 µs 당) → 16.16/ESIT
        let fs = |v: u64| (v << 2) * e / 1000;
        // 16.16 (µ프레임 = 125 µs 당) → 16.16/ESIT. USB 2.0 §5.12.4.2 p102: 고속은 unsigned 12.13 을 4바이트 16.16 자리에 맞추고
        // "가장 위 네 비트는 0" — 그 네 비트는 가리고 읽음(소수 첫 13비트만 필수, 아래 3비트는 장치에 따라 있음)
        let hs = |v: u64| (v & 0x0FFF_FFFF) * e / 125;
        // 16.16 (프레임당)
        let fs32 = |v: u64| v * e / 1000;
        let tries: [Option<u64>; 2] = if high_speed {
            [(raw.len() >= 4).then(|| hs(le(4))), (raw.len() >= 3).then(|| fs(le(3) & 0xff_ffff))]
        } else {
            [(raw.len() >= 3).then(|| fs(le(3) & 0xff_ffff)), (raw.len() >= 4).then(|| fs32(le(4)))]
        };
        for v in tries.into_iter().flatten() {
            if self.accept(v) {
                return true;
            }
        }
        self.fb_bad += 1;
        false
    }
}

/// 장치 쪽 PCM 형식(Type I).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pcm {
    /// 표본율(Hz)
    pub rate: u32,
    /// 채널 수(1 = 모노, 2 = 스테레오, 그 이상은 앞 두 채널에 왼쪽·오른쪽, 나머지 0)
    pub channels: u8,
    /// 표본 하나가 차지하는 바이트(UAC1 bSubFrameSize / UAC2 bSubslotSize: 1..=4)
    pub subslot: u8,
    /// 실제 비트 수(bBitResolution)
    pub bits: u8,
}

impl Pcm {
    pub const STEREO_48K_16: Self = Self { rate: 48_000, channels: 2, subslot: 2, bits: 16 };

    /// 한 프레임(모든 채널 한 번)의 바이트.
    pub fn frame_bytes(&self) -> usize {
        usize::from(self.channels.max(1)) * usize::from(self.subslot.clamp(1, 4))
    }
}

/// 셸 링(48 kHz 스테레오 i16, `[L, R, L, R, …]`)을 장치 표본율로 읽어 장치 형식 바이트로 만든다(선형 보간).
/// 위치는 32.32 고정소수 원본 프레임 수(처음부터 센 값 — 링 칸은 링 길이로 나눈 나머지). 비율이 1 이면 원본 그대로(비트까지 같음).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resampler {
    pos: u64,
    step: u64,
    /// 지난번 [`Self::take_peak`] 뒤 TD 버퍼에 넣은 소리의 가장 큰 크기 (시험판 로그 — 0 이면 0 만 보냄)
    peak: u16,
}

impl Resampler {
    pub fn new(dev_rate: u32) -> Self {
        Self { pos: 0, step: (u64::from(SRC_RATE) << 32) / u64::from(dev_rate.max(1)), peak: 0 }
    }

    /// TD 버퍼에 넣은 소리의 가장 큰 크기를 돌려주고 0 으로
    pub fn take_peak(&mut self) -> u16 {
        core::mem::take(&mut self.peak)
    }

    /// 지금 읽을 자리(32.32).
    pub fn pos(&self) -> u64 {
        self.pos
    }

    /// 읽을 자리를 옮긴다(스트림을 다시 시작할 때 — 끝난 자리로 되감기).
    pub fn seek(&mut self, pos: u64) {
        self.pos = pos;
    }

    /// `frames` 프레임을 `out` 에 쓰고 쓴 바이트 수를 돌려준다(`out` 이 모자라면 들어가는 만큼). `mute` 면 0 을 쓰되 위치는 그대로 나아간다.
    pub fn render(&mut self, src: &[i16], frames: u32, pcm: Pcm, mute: bool, out: &mut [u8]) -> usize {
        let fb = pcm.frame_bytes();
        let n = (frames as usize).min(out.len() / fb);
        let rf = src.len() / 2;
        let sub = usize::from(pcm.subslot.clamp(1, 4));
        let ch = usize::from(pcm.channels.max(1));
        let mut o = 0;
        for _ in 0..n {
            let (l, r) = if mute || rf == 0 {
                (0, 0)
            } else {
                let i = ((self.pos >> 32) % rf as u64) as usize;
                let f = (self.pos & 0xffff_ffff) as i64;
                let (l0, r0) = (i32::from(src[2 * i]), i32::from(src[2 * i + 1]));
                if f == 0 {
                    (l0, r0)
                } else {
                    let j = (i + 1) % rf;
                    let (l1, r1) = (i32::from(src[2 * j]), i32::from(src[2 * j + 1]));
                    (l0 + ((i64::from(l1 - l0) * f) >> 32) as i32, r0 + ((i64::from(r1 - r0) * f) >> 32) as i32)
                }
            };
            self.peak = self.peak.max(l.unsigned_abs().max(r.unsigned_abs()).min(0xFFFF) as u16);
            for c in 0..ch {
                let s = match (ch, c) {
                    (1, _) => (l + r) >> 1,
                    (_, 0) => l,
                    (_, 1) => r,
                    _ => 0,
                };
                // 표본은 subslot 안에서 위쪽(MSB) 정렬, 리틀 엔디언 — 16비트 값을 (subslot×8 − 16) 비트 왼쪽으로
                let v = if sub >= 2 { s << (8 * (sub - 2)) } else { s >> 8 };
                let b = v.to_le_bytes();
                out[o..o + sub].copy_from_slice(&b[..sub]);
                o += sub;
            }
            self.pos = self.pos.wrapping_add(self.step);
        }
        o
    }
}

/// 패킷 버퍼 칸들(DMA). 칸 수는 링에 올려 두는 TD 수보다 많아야 한다(쓰는 칸이 아직 전송 중인 칸과 겹치지 않게).
pub trait PacketBufs {
    /// 칸 수
    fn count(&self) -> usize;
    /// 칸 `i` 의 장치 주소
    fn dev(&self, i: usize) -> u64;
    /// 칸 `i` 에 데이터를 쓴다(OUT)
    fn write(&mut self, i: usize, data: &[u8]);
    /// 칸 `i` 에서 읽는다(IN)
    fn read(&self, i: usize, out: &mut [u8]);
}

/// 스트림 설정.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsoCfg {
    /// 패킷 하나 최대 바이트
    pub max_packet: u16,
    /// 버스트 수 − 1
    pub max_burst: u8,
    /// 초고속 Mult (그 밖은 0)
    pub mult: u8,
    /// ESIT(µs)
    pub esit_us: u32,
    /// 링에 올려 둘 TD 수
    pub depth: usize,
    /// TD 몇 개마다 IOC(완료 알림)
    pub ioc_every: usize,
}

impl IsoCfg {
    /// `depth_us` 만큼 앞서 채우고 `ioc_us` 마다 알림을 받는 설정(둘 다 ESIT 단위로 올림, TD 4..=[`MAX_TDS`]).
    pub fn new(max_packet: u16, max_burst: u8, mult: u8, interval: u8, depth_us: u32, ioc_us: u32) -> Self {
        let esit = esit_us(interval);
        let depth = (depth_us.div_ceil(esit) as usize).clamp(4, MAX_TDS);
        let ioc_every = (ioc_us.div_ceil(esit) as usize).clamp(1, depth / 2);
        Self { max_packet: max_packet.max(1), max_burst, mult, esit_us: esit, depth, ioc_every }
    }

    /// 한 ESIT 에 보낼 수 있는 최대 바이트(Max ESIT Payload), [`MAX_PAYLOAD`] 를 넘지 않게.
    pub fn max_payload(&self) -> usize {
        (usize::from(self.max_packet) * (usize::from(self.max_burst) + 1) * (usize::from(self.mult) + 1)).min(MAX_PAYLOAD)
    }

    /// `len` 바이트 TD 의 Isoch TRB.
    fn trb(&self, dev: u64, len: usize, ioc: bool) -> Trb {
        let packets = len.div_ceil(usize::from(self.max_packet)) as u32;
        let (tbc, tlbpc) = tbc_tlbpc(packets, self.max_burst);
        Trb::isoch(dev, len as u32, tbc, tlbpc, None, if ioc { ctl::IOC } else { 0 })
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Td {
    addr: u64,
    /// OUT: 이 TD 를 다 보내면 원본 위치(32.32) · IN: 패킷 칸 번호
    tag: u64,
}

/// 걸어 둔 TD 들(오래된 것부터).
#[derive(Debug, Clone, Copy)]
struct TdQueue {
    q: [Td; MAX_TDS],
    head: usize,
    n: usize,
}

impl TdQueue {
    const fn new() -> Self {
        Self { q: [Td { addr: 0, tag: 0 }; MAX_TDS], head: 0, n: 0 }
    }
    fn push(&mut self, t: Td) {
        self.q[(self.head + self.n) % MAX_TDS] = t;
        self.n += 1;
    }
    /// TRB 주소 `addr` 인 TD 의 순번(0 = 가장 오래된).
    fn find(&self, addr: u64) -> Option<usize> {
        (0..self.n).find(|&k| self.q[(self.head + k) % MAX_TDS].addr == addr)
    }
    /// 앞에서 `k + 1` 개를 빼고 마지막으로 뺀 것을 돌려준다.
    fn pop_through(&mut self, k: usize) -> Td {
        let t = self.q[(self.head + k) % MAX_TDS];
        self.head = (self.head + k + 1) % MAX_TDS;
        self.n -= k + 1;
        t
    }
    fn clear(&mut self) {
        self.head = 0;
        self.n = 0;
    }
}

/// 등시성 OUT 이벤트 처리 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutEvent {
    /// TD 들이 끝남(개수)
    Done(usize),
    /// 놓친 TD 까지 끝난 것으로 함(개수) — 그 소리는 빠졌다
    Missed(usize),
    /// 링이 비었다 — 걸려 있던 TD 는 모두 끝난 것. 다음 채우기에서 도어벨을 울리면 다시 돈다
    Underrun,
    /// Stop Endpoint 로 멈춤 — 부른 쪽이 읽을 자리를 옮긴 뒤 [`OutStream::discard_all`]
    Stopped,
    /// 오류로 끝난 TD(완료 코드). `recover` 면 끝점이 Error 상태라 복구(Stop/Reset + Set TR Dequeue)와 `discard_all` 이 필요하다
    Error { code: u8, recover: bool },
    /// 이 링의 TD 가 아님
    Foreign,
}

/// 등시성 OUT 계수(시험판 진단·셸 연결 뒤 상태 보기용).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutStats {
    /// 끝난 TD 수
    pub tds: u64,
    /// 링에 넣은 TD 수 (끝난 수와 견주어 "컨트롤러가 TD 를 처리하나"를 본다)
    pub sent: u64,
    pub missed: u32,
    pub underruns: u32,
    pub errors: u32,
    pub last_error: u8,
}

/// 등시성 OUT 링 하나(소리 내보내기).
pub struct OutStream<M: TrbWrite> {
    ring: ProducerRing<M>,
    q: TdQueue,
    next_buf: usize,
    pub cfg: IsoCfg,
    pub pcm: Pcm,
    pub pacer: Pacer,
    rs: Resampler,
    /// 마지막으로 끝난 TD 의 끝 위치(32.32 원본 프레임)
    done: u64,
    since_ioc: usize,
    mute: bool,
    pub stats: OutStats,
}

impl<M: TrbWrite> OutStream<M> {
    pub fn new(ring: ProducerRing<M>, cfg: IsoCfg, pcm: Pcm) -> Self {
        let max_frames = (cfg.max_payload() / pcm.frame_bytes()) as u32;
        Self {
            ring,
            q: TdQueue::new(),
            next_buf: 0,
            cfg,
            pcm,
            pacer: Pacer::new(pcm.rate, cfg.esit_us, max_frames),
            rs: Resampler::new(pcm.rate),
            done: 0,
            since_ioc: 0,
            mute: false,
            stats: OutStats::default(),
        }
    }

    /// 소프트웨어 음 끄기(장치에 음 끄기 컨트롤이 없을 때 — 0 을 보낸다).
    pub fn set_mute(&mut self, on: bool) {
        self.mute = on;
    }

    /// 링에 걸린 TD 수.
    pub fn queued(&self) -> usize {
        self.q.n
    }

    /// 끝난 원본 프레임 수(처음부터).
    pub fn played_frames(&self) -> u64 {
        self.done >> 32
    }

    /// 셸 링(`ring_frames` 프레임, 스테레오 16비트) 안의 재생 위치(바이트) — HDA 의 LPIB 와 같은 뜻.
    pub fn raw_pos(&self, ring_frames: usize) -> u32 {
        if ring_frames == 0 {
            return 0;
        }
        ((self.played_frames() % ring_frames as u64) * 4) as u32
    }

    /// TD 버퍼에 넣은 소리의 가장 큰 크기 (지난번 부른 뒤, 음 끄기 중이면 0)
    pub fn take_peak(&mut self) -> u16 {
        self.rs.take_peak()
    }

    /// 링을 `depth` 까지 채운다. 넣은 TD 수를 돌려준다(0 이 아니면 부른 쪽이 도어벨을 울린다).
    pub fn fill<B: PacketBufs>(&mut self, src: &[i16], bufs: &mut B) -> usize {
        let mut scratch = [0u8; MAX_PAYLOAD];
        let depth = self.cfg.depth.min(bufs.count().saturating_sub(1));
        let mut pushed = 0;
        while self.q.n < depth && self.ring.free() > 0 {
            let frames = self.pacer.next_frames();
            let len = self.rs.render(src, frames, self.pcm, self.mute, &mut scratch[..self.cfg.max_payload()]);
            let slot = self.next_buf;
            self.next_buf = (slot + 1) % bufs.count();
            bufs.write(slot, &scratch[..len]);
            self.since_ioc += 1;
            let ioc = self.since_ioc >= self.cfg.ioc_every;
            if ioc {
                self.since_ioc = 0;
            }
            let Ok(addr) = self.ring.push(self.cfg.trb(bufs.dev(slot), len, ioc)) else { break };
            self.q.push(Td { addr, tag: self.rs.pos() });
            pushed += 1;
        }
        self.stats.sent += pushed as u64;
        pushed
    }

    /// 앞에서 `k + 1` 개 TD 를 끝난 것으로.
    fn retire_through(&mut self, k: usize) -> usize {
        let t = self.q.pop_through(k);
        let _ = self.ring.retire_to(t.addr);
        self.done = t.tag;
        self.stats.tds += (k + 1) as u64;
        k + 1
    }

    /// 이 끝점의 전송 이벤트 하나를 처리한다.
    pub fn on_event(&mut self, e: &Trb) -> OutEvent {
        let c = e.completion_code();
        if c == code::RING_UNDERRUN {
            // 링이 비었다 = 걸린 TD 는 모두 끝남(IOC 없는 꼬리 TD 들도). TRB 주소는 다음 쓸 칸이라 쓰지 않는다(§4.10.3.1).
            if self.q.n > 0 {
                self.retire_through(self.q.n - 1);
            }
            self.stats.underruns += 1;
            self.since_ioc = 0;
            return OutEvent::Underrun;
        }
        if code::is_stopped(c) {
            return OutEvent::Stopped;
        }
        let Some(k) = self.q.find(e.param) else { return OutEvent::Foreign };
        let n = self.retire_through(k);
        match c {
            code::SUCCESS | code::SHORT_PACKET => OutEvent::Done(n),
            code::MISSED_SERVICE => {
                self.stats.missed += 1;
                OutEvent::Missed(n)
            }
            _ => {
                self.stats.errors += 1;
                self.stats.last_error = c;
                OutEvent::Error { code: c, recover: c == code::TRB_ERROR }
            }
        }
    }

    /// 끝점을 멈추고 읽을 자리를 [`Self::enqueue_state`] 로 옮긴 뒤 부른다: 걸린 TD 를 버리고, 끝나지 않은 소리를 다시 보내도록 읽을 자리를 끝난 곳으로 되감는다.
    pub fn discard_all(&mut self) {
        self.ring.discard_in_flight();
        self.q.clear();
        self.rs.seek(self.done);
        self.pacer.reset();
        self.since_ioc = 0;
    }

    /// 링의 다음 쓸 칸(장치 주소, 사이클) — Set TR Dequeue 에 줄 값.
    pub fn enqueue_state(&self) -> (u64, bool) {
        self.ring.enqueue_state()
    }

    /// 링 시작(장치 주소, 사이클) — 끝점 문맥의 TR Dequeue Pointer.
    pub fn start(&self) -> (u64, bool) {
        self.ring.start()
    }

    /// 링 메모리(시험).
    pub fn ring_mem(&self) -> &M {
        self.ring.mem()
    }

    /// 링을 끝내고 메모리를 돌려받는다.
    pub fn into_mem(self) -> M {
        self.ring.into_mem()
    }
}

/// 등시성 IN 이벤트 처리 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InEvent {
    /// 패킷 칸 `slot` 에 `len` 바이트가 왔다(그 TD 까지 끝남)
    Data { slot: usize, len: usize },
    /// 끝났는데 데이터 없음(놓침·오류)
    Empty,
    /// 링이 비었다(Ring Overrun) — 다음 채우기에서 다시
    Overrun,
    Stopped,
    Foreign,
}

/// 등시성 IN 링 하나(피드백 끝점 — 작은 패킷을 계속 받는다).
pub struct InStream<M: TrbWrite> {
    ring: ProducerRing<M>,
    q: TdQueue,
    next_buf: usize,
    pub cfg: IsoCfg,
    /// 요청 길이(바이트)
    len: usize,
    since_ioc: usize,
    pub overruns: u32,
    /// 짧게 끝난 TD 도 알림을 받는다(ISP) — [`Self::on_event_each`] 로 모든 패킷의 길이를 알 때
    short_events: bool,
}

impl<M: TrbWrite> InStream<M> {
    pub fn new(ring: ProducerRing<M>, cfg: IsoCfg, len: usize) -> Self {
        Self { ring, q: TdQueue::new(), next_buf: 0, cfg, len: len.min(cfg.max_payload()), since_ioc: 0, overruns: 0, short_events: false }
    }

    /// 모든 패킷을 쓰는 스트림(영상): 짧은 패킷마다 알림을 받아, 알림 없이 지나간 TD 는 가득 찬 것으로 안다.
    pub fn with_short_events(mut self) -> Self {
        self.short_events = true;
        self
    }

    /// 이벤트 하나로 끝난 TD 를 오래된 것부터 `done(칸, 길이)` 에 넘긴다. 길이 `None` = 데이터를 못 받음(놓침·오류).
    /// [`Self::with_short_events`] 로 만든 스트림에만 맞다.
    pub fn on_event_each(&mut self, e: &Trb, done: &mut dyn FnMut(usize, Option<usize>)) -> InEvent {
        let c = e.completion_code();
        if c == code::RING_OVERRUN {
            // 링이 비었다: 걸려 있던 것은 알림 없이 가득 찼던 것
            while self.q.n > 0 {
                let t = self.q.pop_through(0);
                let _ = self.ring.retire_to(t.addr);
                done(t.tag as usize, Some(self.len));
            }
            self.overruns += 1;
            self.since_ioc = 0;
            return InEvent::Overrun;
        }
        if code::is_stopped(c) {
            return InEvent::Stopped;
        }
        let Some(k) = self.q.find(e.param) else { return InEvent::Foreign };
        for _ in 0..k {
            let t = self.q.pop_through(0);
            let _ = self.ring.retire_to(t.addr);
            done(t.tag as usize, Some(self.len));
        }
        let t = self.q.pop_through(0);
        let _ = self.ring.retire_to(t.addr);
        if code::is_ok(c) {
            let len = self.len.saturating_sub(e.residual() as usize);
            done(t.tag as usize, Some(len));
            InEvent::Data { slot: t.tag as usize, len }
        } else {
            done(t.tag as usize, None);
            InEvent::Empty
        }
    }

    pub fn queued(&self) -> usize {
        self.q.n
    }

    /// 링을 채운다. 넣은 TD 수.
    pub fn fill<B: PacketBufs>(&mut self, bufs: &mut B) -> usize {
        let depth = self.cfg.depth.min(bufs.count().saturating_sub(1));
        let mut pushed = 0;
        while self.q.n < depth && self.ring.free() > 0 {
            let slot = self.next_buf;
            self.next_buf = (slot + 1) % bufs.count();
            self.since_ioc += 1;
            let ioc = self.since_ioc >= self.cfg.ioc_every;
            if ioc {
                self.since_ioc = 0;
            }
            let mut trb = self.cfg.trb(bufs.dev(slot), self.len, ioc);
            if self.short_events {
                trb.control |= ctl::ISP;
            }
            let Ok(addr) = self.ring.push(trb) else { break };
            self.q.push(Td { addr, tag: slot as u64 });
            pushed += 1;
        }
        pushed
    }

    pub fn on_event(&mut self, e: &Trb) -> InEvent {
        let c = e.completion_code();
        if c == code::RING_OVERRUN {
            if self.q.n > 0 {
                let t = self.q.pop_through(self.q.n - 1);
                let _ = self.ring.retire_to(t.addr);
            }
            self.overruns += 1;
            self.since_ioc = 0;
            return InEvent::Overrun;
        }
        if code::is_stopped(c) {
            return InEvent::Stopped;
        }
        let Some(k) = self.q.find(e.param) else { return InEvent::Foreign };
        let t = self.q.pop_through(k);
        let _ = self.ring.retire_to(t.addr);
        if code::is_ok(c) {
            InEvent::Data { slot: t.tag as usize, len: self.len.saturating_sub(e.residual() as usize) }
        } else {
            InEvent::Empty
        }
    }

    /// [`OutStream::discard_all`] 과 같음.
    pub fn discard_all(&mut self) {
        self.ring.discard_in_flight();
        self.q.clear();
        self.since_ioc = 0;
    }

    pub fn enqueue_state(&self) -> (u64, bool) {
        self.ring.enqueue_state()
    }

    pub fn start(&self) -> (u64, bool) {
        self.ring.start()
    }

    pub fn into_mem(self) -> M {
        self.ring.into_mem()
    }
}

/// "다른 코어가 살아 있나" 판정 — 상대 코어는 **센 값**만 올리고, 시각은 이 코어의 시계로만 잰다.
/// 두 코어의 TSC 를 서로 빼면 안 된다: 코어마다 TSC 가 다를 수 있는 PC(2026-12-19 시험 PC 1, AMD)에서 IO 코어 시각 − 메인 코어 시각이
/// 늘 "아주 오래 전"이 되어 USB 소리를 계속 0 으로 바꿨다 (셸 링에는 소리, 공유 링·TD 는 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Liveness {
    seen: u64,
    at: u64,
}

impl Liveness {
    /// 지금(`now`, 이 코어 시계)부터 센다
    pub fn reset(&mut self, beat: u64, now: u64) {
        (self.seen, self.at) = (beat, now);
    }

    /// `beat` = 상대가 올린 센 값. 마지막으로 바뀐 뒤 `stale` 눈금 넘게 그대로면 `false`.
    pub fn alive(&mut self, beat: u64, now: u64, stale: u64) -> bool {
        if beat != self.seen {
            (self.seen, self.at) = (beat, now);
        }
        now.wrapping_sub(self.at) <= stale
    }
}


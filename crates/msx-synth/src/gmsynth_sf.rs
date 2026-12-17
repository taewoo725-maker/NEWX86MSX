// made in Kim.T.W. 수정일 : 2026-12-07
//! gmsynth.c 의 SoundFont(SF2) 방식 — 9.0.23 `gm_load_sf2`·`gm_load_sf2_stream`·`gm_unload_sf2`·`gm_sf2_presets`·`sf_note_on`·`sf_voice`·`sf_sample`·`voice_filter`.
//!
//! `gmsynth.rs` 의 자식 모듈이라 `GmSynth`·`Voice`·`Chan` 의 비공개 필드를 그대로 쓴다. 정수만 쓰고 힙은 쓰지 않는다.
//! - SoundFont 자료 [`SfData`] 는 칸(0 = GM 음원, 1 = GS 기계)마다 하나 — [`super::Gm5`] 가 `GM_SF_MAX` 개를 가진다.
//! - 자료와 샘플 캐시 풀은 부르는 쪽이 `'static` 조각으로 준다 (C 의 "data는 계속 살아 있어야 함"). 이 크레이트는 `unsafe` 금지라 포인터 대신 조각 안의 위치를 쓴다.
//! - 잘못된 파일은 C 와 달리 어떤 바이트열이어도 오류 코드(-1)나 무음으로 끝난다 (모든 읽기는 범위 검사, 덧셈은 넓은 정수) — 올바른 파일에서는 C 와 같은 결과.

use super::*;

/// SoundFont 칸 수 (0 = GM 음원, 1 = GS 기계)
pub const GM_SF_MAX: usize = 2;
/// 샘플 캐시 칸 수 (아주 큰 SoundFont 방식)
pub const SC_N: usize = 1024;
const EV_W: usize = SC_N / 32;

/// 아주 큰 SoundFont 의 샘플을 파일에서 읽는 함수: `rd(ctx, 파일 안 위치, buf)`, 성공 0. `ctx` 는 부르는 쪽이 정하는 값 (C 판에는 없는 덧붙임).
pub type GmRdFn = fn(ctx: usize, off: u32, buf: &mut [u8]) -> i32;

/// 발생기 번호
const G_START: usize = 0;
const G_END: usize = 1;
const G_LSTART: usize = 2;
const G_LEND: usize = 3;
const G_STARTC: usize = 4;
const G_FC: usize = 8;
const G_Q: usize = 9;
const G_ENDC: usize = 12;
const G_CHO: usize = 15;
const G_REV: usize = 16;
const G_PAN: usize = 17;
const G_DELAY: usize = 33;
const G_ATTACK: usize = 34;
const G_HOLD: usize = 35;
const G_DECAY: usize = 36;
const G_SUSTAIN: usize = 37;
const G_RELEASE: usize = 38;
const G_INST: usize = 41;
const G_KEYR: usize = 43;
const G_VELR: usize = 44;
const G_LSTARTC: usize = 45;
const G_KEYNUM: usize = 46;
const G_VEL: usize = 47;
const G_ATTEN: usize = 48;
const G_LENDC: usize = 50;
const G_COARSE: usize = 51;
const G_FINE: usize = 52;
const G_SAMPLE: usize = 53;
const G_MODES: usize = 54;
const G_SCALE: usize = 56;
const G_EXCL: usize = 57;
const G_ROOT: usize = 58;
const G_N: usize = 61;

#[derive(Clone, Copy)]
struct Tab {
    off: u32,
    n: u32,
}

impl Tab {
    const ZERO: Tab = Tab { off: 0, n: 0 };
}

/// 읽어 둔 샘플 (bytes 0 = 빈 칸)
#[derive(Clone, Copy)]
struct ScEnt {
    s: u32,
    e: u32,
    off: u32,
    bytes: u32,
    seq: u32,
}

/// 칸 하나의 SoundFont 자료 (C 의 `SfData`).
pub struct SfData {
    /// 올려 둔 파일 전체 (메모리 방식). 큰 파일 방식에서는 빈 조각.
    data: &'static [u8],
    /// 큰 파일 방식의 풀: 앞쪽에 pdta, 그 뒤(`hb` 부터)에 샘플 캐시.
    pool: &'static mut [u8],
    phdr: Tab,
    pbag: Tab,
    pgen: Tab,
    inst: Tab,
    ibag: Tab,
    igen: Tab,
    shdr: Tab,
    /// smpl 덩어리가 있었나 (C 의 `sf_smp != NULL`)
    has_smp: bool,
    /// smpl 덩어리의 위치 (메모리 방식: `data` 안, 큰 파일 방식: 파일 안), 표본 수
    smp_off: u32,
    nsmp: u32,
    ok: bool,
    stream: bool,
    rd: Option<GmRdFn>,
    rdctx: usize,
    sc: [ScEnt; SC_N],
    /// 캐시 시작 위치 (풀 안), 캐시 크기, 쓰는 자리, 순번
    hb: u32,
    cap: u32,
    wp: u32,
    seq: u32,
    /// 밀려난 캐시 칸: 이번 `cache_get` 에서 (자기 인스턴스 목소리를 끌 때), 아직 다른 인스턴스에 알리지 않은 것
    ev_new: [u32; EV_W],
    ev_pend: [u32; EV_W],
    ev_any: bool,
    /// 이 칸의 번호 (목소리가 어느 칸의 자료를 읽는지 기억하게)
    slot: u8,
}

#[inline]
fn tag(d: &[u8], o: u64, t: &[u8; 4]) -> bool {
    let o = o as usize;
    d.get(o..o + 4).is_some_and(|x| x == t)
}

#[inline]
fn rd32(d: &[u8], o: u64) -> u32 {
    let o = o as usize;
    match d.get(o..o + 4) {
        Some(x) => u32::from_le_bytes([x[0], x[1], x[2], x[3]]),
        None => 0,
    }
}

impl Default for SfData {
    fn default() -> Self {
        Self::new()
    }
}

impl SfData {
    pub const fn new() -> SfData {
        Self::with_slot(0)
    }

    pub(super) const fn with_slot(slot: u8) -> SfData {
        SfData {
            data: &[],
            pool: &mut [],
            phdr: Tab::ZERO,
            pbag: Tab::ZERO,
            pgen: Tab::ZERO,
            inst: Tab::ZERO,
            ibag: Tab::ZERO,
            igen: Tab::ZERO,
            shdr: Tab::ZERO,
            has_smp: false,
            smp_off: 0,
            nsmp: 0,
            ok: false,
            stream: false,
            rd: None,
            rdctx: 0,
            sc: [ScEnt { s: 0, e: 0, off: 0, bytes: 0, seq: 0 }; SC_N],
            hb: 0,
            cap: 0,
            wp: 0,
            seq: 0,
            ev_new: [0; EV_W],
            ev_pend: [0; EV_W],
            ev_any: false,
            slot,
        }
    }

    /// 불러온 프리셋 수 (0 = 없음)
    pub fn presets(&self) -> usize {
        if self.ok { self.phdr.n.saturating_sub(1) as usize } else { 0 }
    }

    /// 쓸 수 있게 불려 있나
    pub fn is_loaded(&self) -> bool {
        self.ok
    }

    /// 읽을 자료 (pdta 가 있는 곳): 메모리 방식은 파일 전체, 큰 파일 방식은 풀
    fn tab(&self) -> &[u8] {
        if self.stream { &*self.pool } else { self.data }
    }

    fn b(&self, o: u64) -> u32 {
        u32::from(self.tab().get(o as usize).copied().unwrap_or(0))
    }
    fn r16(&self, o: u64) -> u32 {
        self.b(o) | self.b(o + 1) << 8
    }
    fn r32(&self, o: u64) -> u32 {
        self.r16(o) | self.r16(o + 2) << 16
    }

    fn clear(&mut self) {
        self.data = &[];
        self.pool = &mut [];
        self.phdr = Tab::ZERO;
        self.pbag = Tab::ZERO;
        self.pgen = Tab::ZERO;
        self.inst = Tab::ZERO;
        self.ibag = Tab::ZERO;
        self.igen = Tab::ZERO;
        self.shdr = Tab::ZERO;
        self.has_smp = false;
        self.smp_off = 0;
        self.nsmp = 0;
        self.ok = false;
        self.stream = false;
        self.rd = None;
        self.rdctx = 0;
        self.sc = [ScEnt { s: 0, e: 0, off: 0, bytes: 0, seq: 0 }; SC_N];
        self.hb = 0;
        self.cap = 0;
        self.wp = 0;
        self.seq = 0;
        self.ev_new = [0; EV_W];
        self.ev_pend = [0; EV_W];
        self.ev_any = false;
    }

    /// pdta 의 덩어리 이름으로 표 위치 기록 (`c` = 자료 시작 위치, `n` = 바이트 수)
    fn set_pdta(&mut self, name: &[u8], c: u64, n: u32) {
        let off = c as u32;
        match name {
            b"phdr" => self.phdr = Tab { off, n: n / 38 },
            b"pbag" => self.pbag = Tab { off, n: n / 4 },
            b"pgen" => self.pgen = Tab { off, n: n / 4 },
            b"inst" => self.inst = Tab { off, n: n / 22 },
            b"ibag" => self.ibag = Tab { off, n: n / 4 },
            b"igen" => self.igen = Tab { off, n: n / 4 },
            b"shdr" => self.shdr = Tab { off, n: n / 46 },
            _ => {}
        }
    }

    fn tables_ok(&self, need_smp: bool) -> bool {
        !(need_smp && !self.has_smp) && self.phdr.n >= 2 && self.pbag.n >= 2 && self.pgen.n != 0 && self.inst.n >= 2 && self.ibag.n >= 2 && self.igen.n != 0 && self.shdr.n >= 2
    }

    /// 메모리 방식: RIFF sfbk 를 읽음 (C `gm_load_sf2`). 0 성공, -1 형식 오류. 부르는 쪽이 목소리를 끄고 음량을 다시 재게 한다.
    pub(super) fn load_mem(&mut self, d: &'static [u8]) -> i32 {
        self.clear();
        let len = d.len().min(u32::MAX as usize) as u64;
        if len < 12 || !tag(d, 0, b"RIFF") || !tag(d, 8, b"sfbk") {
            return -1;
        }
        self.data = d;
        let end = (8 + u64::from(rd32(d, 4))).min(len);
        let mut o = 12u64;
        while o + 12 <= end {
            let sz = u64::from(rd32(d, o + 4));
            if tag(d, o, b"LIST") {
                let le = (o + 8 + sz).min(end);
                let mut s = o + 12;
                while s + 8 <= le {
                    let n = u64::from(rd32(d, s + 4));
                    let c = s + 8;
                    if c + n > le {
                        break;
                    }
                    if tag(d, o + 8, b"sdta") && tag(d, s, b"smpl") {
                        self.has_smp = true;
                        self.smp_off = c as u32;
                        self.nsmp = (n / 2) as u32;
                    }
                    if tag(d, o + 8, b"pdta") {
                        let name = [d[s as usize], d[s as usize + 1], d[s as usize + 2], d[s as usize + 3]];
                        self.set_pdta(&name, c, n as u32);
                    }
                    s += 8 + n + (n & 1);
                }
            }
            o += 8 + sz + (sz & 1);
        }
        if !self.tables_ok(true) {
            self.data = &[];
            return -1;
        }
        self.ok = true;
        0
    }

    /// 큰 파일 방식 (C `gm_load_sf2_stream`): pdta 만 `pool` 앞쪽에 읽고 나머지는 샘플 캐시로 쓴다.
    /// 0 성공, -1 형식 오류·풀 부족 (pdta 크기 + 1 MiB 이상 필요).
    pub(super) fn load_stream(&mut self, rd: GmRdFn, ctx: usize, fsize: u32, pool: &'static mut [u8]) -> i32 {
        self.clear();
        let cap = pool.len().min(u32::MAX as usize) as u32;
        let mut h = [0u8; 12];
        let mut c8 = [0u8; 8];
        if fsize < 12 || rd(ctx, 0, &mut h) != 0 || !tag(&h, 0, b"RIFF") || !tag(&h, 8, b"sfbk") {
            return -1;
        }
        let end = (8 + u64::from(rd32(&h, 4))).min(u64::from(fsize));
        let (mut sm_off, mut sm_n, mut pd_off, mut pd_n) = (0u32, 0u32, 0u32, 0u32);
        let mut o = 12u64;
        while o + 12 <= end {
            if rd(ctx, o as u32, &mut h) != 0 {
                return -1;
            }
            let sz = u64::from(rd32(&h, 4));
            if tag(&h, 0, b"LIST") {
                if tag(&h, 8, b"sdta") {
                    let mut s = o + 12;
                    while s + 8 <= o + 8 + sz && s + 8 <= end {
                        if rd(ctx, s as u32, &mut c8) != 0 {
                            return -1;
                        }
                        let n = u64::from(rd32(&c8, 4));
                        if tag(&c8, 0, b"smpl") {
                            sm_off = (s + 8) as u32;
                            sm_n = n as u32;
                        }
                        s += 8 + n + (n & 1);
                    }
                } else if tag(&h, 8, b"pdta") {
                    pd_off = (o + 8) as u32;
                    pd_n = sz as u32;
                }
            }
            o += 8 + sz + (sz & 1);
        }
        if sm_n == 0 || pd_n < 12 || u64::from(pd_n) + (1u64 << 20) > u64::from(cap) || u64::from(sm_off) + u64::from(sm_n) > u64::from(fsize) {
            return -1;
        }
        if rd(ctx, pd_off, &mut pool[..pd_n as usize]) != 0 {
            return -1;
        }
        // 표는 풀 앞쪽 (pdta 복사본) 을 가리킨다
        self.pool = pool;
        self.stream = true;
        let mut s = 4u64;
        while s + 8 <= u64::from(pd_n) {
            let n = u64::from(rd32(self.pool, s + 4));
            let c = s + 8;
            if c + n > u64::from(pd_n) {
                break;
            }
            let name = [self.pool[s as usize], self.pool[s as usize + 1], self.pool[s as usize + 2], self.pool[s as usize + 3]];
            self.set_pdta(&name, c, n as u32);
            s += 8 + n + (n & 1);
        }
        if !self.tables_ok(false) {
            self.clear();
            return -1;
        }
        let hb = (pd_n + 15) & !15;
        self.hb = hb;
        self.cap = (cap - hb) & !15;
        self.wp = 0;
        self.seq = 0;
        self.rd = Some(rd);
        self.rdctx = ctx;
        self.smp_off = sm_off;
        self.nsmp = sm_n / 2;
        self.ok = true;
        0
    }

    /// 내림 (C `gm_unload_sf2` 의 이쪽 몫)
    pub(super) fn unload(&mut self) {
        self.clear();
    }

    /// 캐시 칸 i 를 밀어냄 — 그 칸의 샘플을 쓰는 목소리를 끌 수 있게 기록
    fn evict(&mut self, i: usize) {
        self.ev_new[i >> 5] |= 1 << (i & 31);
        self.ev_pend[i >> 5] |= 1 << (i & 31);
        self.ev_any = true;
        self.sc[i].bytes = 0;
    }

    /// 표본 `[start, *endp)` 를 캐시에 담아 (칸 번호, 목소리가 쓸 바탕 위치) 를 돌려줌 (실패 None). 너무 긴 샘플은 끝을 자름.
    /// 바탕 위치 = 풀 안 위치 − start × 2 (wrapping) → 표본 p 는 `pool[base + p × 2]`.
    fn cache_get(&mut self, start: u32, endp: &mut u32) -> Option<(u16, u32)> {
        let mut end = *endp;
        if end - start > (4u32 << 20) {
            end = start + (4u32 << 20);
        }
        *endp = end;
        self.ev_new = [0; EV_W];
        for i in 0..SC_N {
            let e = self.sc[i];
            if e.bytes != 0 && e.s == start && e.e == end {
                self.seq = self.seq.wrapping_add(1);
                self.sc[i].seq = self.seq;
                return Some((i as u16, (self.hb + e.off).wrapping_sub(start.wrapping_mul(2))));
            }
        }
        let n = end - start;
        let bytes = ((n + 2) * 2 + 15) & !15u32;
        if bytes > self.cap {
            return None;
        }
        if u64::from(self.wp) + u64::from(bytes) > u64::from(self.cap) {
            self.wp = 0;
        }
        for i in 0..SC_N {
            let e = self.sc[i];
            if e.bytes != 0 && u64::from(e.off) < u64::from(self.wp) + u64::from(bytes) && u64::from(e.off) + u64::from(e.bytes) > u64::from(self.wp) {
                self.evict(i);
            }
        }
        let mut slot: i32 = -1;
        for i in 0..SC_N {
            if self.sc[i].bytes == 0 {
                slot = i as i32;
                break;
            }
        }
        if slot < 0 {
            let mut s = 0usize;
            for i in 1..SC_N {
                if self.sc[i].seq < self.sc[s].seq {
                    s = i;
                }
            }
            self.evict(s);
            slot = s as i32;
        }
        let slot = slot as usize;
        let dst = self.hb as usize + self.wp as usize;
        let foff = u64::from(self.smp_off) + u64::from(start) * 2;
        if foff > u64::from(u32::MAX) {
            return None;
        }
        let rd = self.rd?;
        let buf = self.pool.get_mut(dst..dst + n as usize * 2)?;
        if rd(self.rdctx, foff as u32, buf) != 0 {
            return None;
        }
        let pad = self.pool.get_mut(dst + n as usize * 2..dst + bytes as usize)?;
        pad.fill(0);
        self.seq = self.seq.wrapping_add(1);
        self.sc[slot] = ScEnt { s: start, e: end, off: self.wp, bytes, seq: self.seq };
        self.wp += bytes;
        Some((slot as u16, (dst as u32).wrapping_sub(start.wrapping_mul(2))))
    }

    /// 목소리가 쓰는 표본 p (범위 밖은 0)
    #[inline]
    fn smp(&self, stream: bool, base: u32, p: u32) -> i32 {
        let i = base.wrapping_add(p.wrapping_mul(2)) as usize;
        let src: &[u8] = if stream { &*self.pool } else { self.data };
        match src.get(i..i + 2) {
            Some(x) => i32::from(i16::from_le_bytes([x[0], x[1]])),
            None => 0,
        }
    }

    fn find_preset(&self, bank: i32, prog: i32) -> i32 {
        let mut i = 0u32;
        while i + 1 < self.phdr.n {
            let o = u64::from(self.phdr.off) + u64::from(i) * 38;
            if self.r16(o + 22) as i32 == bank && self.r16(o + 20) as i32 == prog {
                return i as i32;
            }
            i += 1;
        }
        -1
    }

    /// 발생기 목록 `[g0, g1)` 을 `g` 에 적용
    fn apply_gens(&self, tb: Tab, g0: u32, g1: u32, g: &mut [i16; G_N]) {
        let mut k = g0;
        while k < g1 && k < tb.n {
            let o = u64::from(tb.off) + u64::from(k) * 4;
            let op = self.r16(o) as usize;
            if op < G_N {
                g[op] = self.r16(o + 2) as u16 as i16;
            }
            k += 1;
        }
    }
}

fn inst_defaults(g: &mut [i16; G_N]) {
    *g = [0; G_N];
    g[G_FC] = 13500;
    g[G_DELAY] = -12000;
    g[G_ATTACK] = -12000;
    g[G_HOLD] = -12000;
    g[G_DECAY] = -12000;
    g[G_RELEASE] = -12000;
    g[G_SCALE] = 100;
    g[G_ROOT] = -1;
    g[G_KEYNUM] = -1;
    g[G_VEL] = -1;
    g[G_KEYR] = (127 << 8) as i16;
    g[G_VELR] = (127 << 8) as i16;
}

fn in_range(r: i16, x: i32) -> bool {
    let lo = i32::from(r) & 0xFF;
    let hi = (i32::from(r) >> 8) & 0xFF;
    x >= lo && x <= hi
}

/// 타임센트 → 표본 수
fn tc_samples(tc: i32) -> u32 {
    if tc <= -12000 {
        return 0;
    }
    let tc = tc.min(8000);
    ((SR as u64 * u64::from(pow2_q16(tc))) >> 16) as u32
}

#[inline]
fn cb_at(i: i32) -> i32 {
    i32::from(GM_CB[(i.max(0) as usize).min(1440)])
}

/// 거르개 계수: 차단 센트 → Chamberlin f = 2 sin(π fc / SR) (Q15), 공명 센티벨 → 감쇠 q = 1/Q (Q15)
pub(super) fn voice_filter(x: &mut Voice, c: &Chan) {
    let mut fc = x.fc_base + (i32::from(c.cutoff) - 64) * 60;
    let mut qcb = x.q_base + (i32::from(c.reso) - 64) * 15;
    if fc >= 13000 {
        x.f_f = 0; // 13000 센트 ≈ 14.5 kHz 넘으면 거르지 않음
        return;
    }
    if fc < 1500 {
        fc = 1500;
    }
    let mut hz = (((8176u64 * u64::from(pow2_q16(fc))) >> 16) as u32) / 1000; // 8.176 Hz × 2^(fc/1200)
    if hz > (SR / 7) as u32 {
        hz = (SR / 7) as u32;
    }
    let ph = (u64::from(hz) * 512 / SR as u64) as i32; // gm_sin 1024 칸 = 2π → π fc/SR = hz×512/SR 칸
    let mut f = i32::from(GM_SIN[(ph & 1023) as usize]) * 4; // 2 sin (Q15, gm_sin 크기 16383)
    if f < 64 {
        f = 64;
    }
    qcb = qcb.clamp(0, 960);
    let mut q = cb_at(qcb) * 2; // 1/Q = 10^(−cB/200)
    if q < 3000 {
        q = 3000;
    }
    x.f_f = f;
    x.f_q = q;
}

pub(super) fn sf_pitch(x: &mut Voice, c: &Chan) {
    let mut cc = x.cents + bend_cents(c) + vibrato(c);
    if cc > 4800 {
        cc = 4800;
    }
    if x.sinc == 0 {
        x.sinc = ((u64::from(x.srate) << 16) / SR as u64) as u32;
    }
    x.inc = ((u64::from(x.sinc) * u64::from(pow2_q16(cc))) >> 16) as u32;
}

/// 표본 하나 (엔벌로프 + 선형 보간). 목소리가 끝나면 `on = 0`.
pub(super) fn sf_sample(x: &mut Voice, sf: Option<&[SfData; GM_SF_MAX]>) -> i32 {
    // 엔벌로프 (감쇠 센티벨 Q8, 어택은 크기로)
    let amp: i32;
    match x.est {
        0 => {
            let o = x.ecnt;
            x.ecnt = x.ecnt.wrapping_add(1);
            if o >= x.delay_n {
                x.est = 1;
                x.ecnt = 0;
            }
            return 0;
        }
        1 => {
            if x.ecnt >= x.att_n {
                x.est = 2;
                x.ecnt = 0;
                amp = 32767;
            } else {
                x.ecnt += 1;
                x.eamp = x.eamp.wrapping_add(x.att_inc as i32);
                amp = (x.eamp >> 15).min(32767);
            }
        }
        2 => {
            let o = x.ecnt;
            x.ecnt = x.ecnt.wrapping_add(1);
            if o >= x.hold_n {
                x.est = 3;
            }
            amp = 32767;
        }
        3 => {
            x.ecb += x.dec_rate;
            if x.ecb >= x.sus_cb << 8 {
                x.ecb = x.sus_cb << 8;
                x.est = 4;
            }
            amp = cb_at(x.ecb >> 8);
        }
        4 => {
            amp = cb_at(x.ecb >> 8);
            if x.sus_cb >= 1000 {
                x.on = 0;
                return 0;
            }
        }
        _ => {
            x.ecb += x.rel_rate;
            if x.ecb >= 1000 << 8 {
                x.on = 0;
                return 0;
            }
            amp = cb_at(x.ecb >> 8);
        }
    }
    // 표본: 선형 보간
    let p = x.pos;
    let mut q = p.wrapping_add(1);
    let lp = x.loop_ == 1 || (x.loop_ == 3 && x.released == 0);
    if lp && q >= x.le {
        q = x.ls;
    }
    if q >= x.end {
        q = p;
    }
    // 표본은 목소리가 만들어질 때의 칸에서 읽는다 (C 의 `smp` 포인터 — 음량 재기 인스턴스는 도중에 칸이 바뀌어도 읽던 곳에서 계속)
    let (s0, s1) = match sf {
        Some(sf) => {
            let d = &sf[usize::from(x.smp_slot) & (GM_SF_MAX - 1)];
            (d.smp(x.smp_stream != 0, x.smp_base, p), d.smp(x.smp_stream != 0, x.smp_base, q))
        }
        None => (0, 0),
    };
    let s = s0 + ((i64::from(s1 - s0) * i64::from(x.frac as i32)) >> 16) as i32;
    x.frac = x.frac.wrapping_add(x.inc);
    x.pos = x.pos.wrapping_add(x.frac >> 16);
    x.frac &= 0xFFFF;
    if lp {
        if x.pos >= x.le {
            let len = x.le - x.ls;
            x.pos = x.ls + (x.pos - x.ls) % len;
        }
    } else if x.pos.wrapping_add(1) >= x.end {
        x.on = 0;
        return 0;
    }
    (s * amp) >> 15
}

impl GmSynth {
    /// 채널 c 의 소리 나는 SoundFont 목소리의 거르개를 다시 셈 (GS NRPN 차단·공명)
    pub(super) fn refilter(&mut self, c: usize) {
        for i in 0..MAXV {
            if self.v[i].on != 0 && usize::from(self.v[i].chn) == c && self.v[i].kind == 2 {
                voice_filter(&mut self.v[i], &self.ch[c]);
            }
        }
    }

    /// 지금 칸의 SoundFont 목소리 모두 끔 (불러오기·내리기)
    pub(super) fn sf_kill_all(&mut self) {
        for x in self.v.iter_mut() {
            if x.kind == 2 {
                x.on = 0;
            }
        }
    }

    /// 밀려난 캐시 칸(`ev` 비트)의 샘플을 쓰는 목소리를 끔 (C `sc_evict`)
    pub(super) fn sf_kill_evicted(&mut self, slot: u8, ev: &[u32; EV_W]) {
        for x in self.v.iter_mut() {
            if x.on != 0 && x.kind == 2 && x.smp_stream != 0 && x.smp_slot == slot {
                let i = usize::from(x.sc_idx);
                if ev[i >> 5] >> (i & 31) & 1 != 0 {
                    x.on = 0;
                }
            }
        }
    }

    fn sf_voice(&mut self, sf: &mut SfData, c: usize, key: i32, vel: i32, g: &[i16; G_N]) {
        let si = u64::from(g[G_SAMPLE] as u16);
        if si + 1 >= u64::from(sf.shdr.n) {
            return;
        }
        let sh = u64::from(sf.shdr.off) + si * 46;
        if sf.r16(sh + 44) & 0x8000 != 0 {
            return; // 롬 샘플
        }
        let start = sf.r32(sh + 20).wrapping_add((i32::from(g[G_START]) + 32768 * i32::from(g[G_STARTC])) as u32);
        let mut end = sf.r32(sh + 24).wrapping_add((i32::from(g[G_END]) + 32768 * i32::from(g[G_ENDC])) as u32);
        let ls = sf.r32(sh + 28).wrapping_add((i32::from(g[G_LSTART]) + 32768 * i32::from(g[G_LSTARTC])) as u32);
        let le = sf.r32(sh + 32).wrapping_add((i32::from(g[G_LEND]) + 32768 * i32::from(g[G_LENDC])) as u32);
        if end > sf.nsmp {
            end = sf.nsmp;
        }
        if u64::from(start) + 2 >= u64::from(end) {
            return;
        }
        let (mut smp_base, mut smp_stream, mut sc_idx) = (sf.smp_off, 0u8, 0u16);
        if sf.stream {
            // 파일에서 읽어 담기 (끝이 잘릴 수 있음)
            match sf.cache_get(start, &mut end) {
                Some((i, base)) => {
                    smp_base = base;
                    smp_stream = 1;
                    sc_idx = i;
                }
                None => {
                    self.sf_note_evictions(sf);
                    return;
                }
            }
            self.sf_note_evictions(sf);
        }
        let xi = self.alloc_voice();
        let mut x = Voice::ZERO;
        self.age = self.age.wrapping_add(1);
        x.on = 1;
        x.chn = c as u8;
        x.key = key as u8;
        x.vel = vel as u8;
        x.kind = 2;
        x.age = self.age;
        x.smp_base = smp_base;
        x.smp_stream = smp_stream;
        x.smp_slot = sf.slot;
        x.sc_idx = sc_idx;
        x.pos = start;
        x.end = end;
        x.loop_ = (g[G_MODES] & 3) as u8;
        if x.loop_ == 2 {
            x.loop_ = 0;
        }
        if ls < start || le > end || le <= ls.wrapping_add(1) || ls >= le {
            x.loop_ = 0;
        }
        x.ls = ls;
        x.le = le;
        let sr = sf.r32(sh + 36);
        x.srate = if sr != 0 { sr } else { SR as u32 };
        let root = if g[G_ROOT] >= 0 { i32::from(g[G_ROOT]) } else { sf.b(sh + 40) as i32 };
        let kk = if g[G_KEYNUM] >= 0 { i32::from(g[G_KEYNUM]) } else { key };
        x.cents = (kk - root) * i32::from(g[G_SCALE]) + i32::from(g[G_COARSE]) * 100 + i32::from(g[G_FINE]) + i32::from(sf.b(sh + 41) as u8 as i8);
        let dr = (self.drum >> c) & 1 != 0;
        let kd = (key & 127) as usize;
        if dr && self.dpit[kd] != 64 {
            x.cents += (i32::from(self.dpit[kd]) - 64) * 100; // GS 드럼 음높이
        }
        sf_pitch(&mut x, &self.ch[c]);
        let vv = if g[G_VEL] >= 0 { i32::from(g[G_VEL]) } else { vel };
        let att = (i32::from(g[G_ATTEN]) * 4 / 10).clamp(0, 1440); // E-mu 방식 0.4배 (흔한 SoundFont가 이것에 맞춤)
        let mut gain = ((i64::from(GM_CB[att as usize]) * i64::from(vel_base(vv))) >> 15) as i32;
        let mut vp = i32::from(g[G_PAN]);
        x.gsend_r = g[G_REV].clamp(0, 1000); // 리버브·코러스 보내기 생성자
        x.gsend_c = g[G_CHO].clamp(0, 1000);
        if dr {
            // GS 드럼 악기별 레벨·좌우·보내기
            gain = (i64::from(gain) * i64::from(sq7(i32::from(self.dlev[kd]))) / 16129) as i32;
            if self.dpan[kd] != 64 {
                vp = if self.dpan[kd] != 0 { (i32::from(self.dpan[kd]) - 64) * 500 / 63 } else { (self.age.wrapping_mul(2654435761) % 1001) as i32 - 500 };
            }
            x.dsend_r = self.drev[kd];
            x.dsend_c = self.dcho[kd];
            if x.dsend_r == 0 && x.dsend_c == 0 {
                x.dsend_r = 1;
            }
        }
        set_pan(&mut x, &self.ch[c], vp, gain);
        x.fc_base = i32::from(g[G_FC]);
        x.q_base = i32::from(g[G_Q]); // SoundFont 거르개 + GS NRPN 차단·공명
        voice_filter(&mut x, &self.ch[c]);
        let cn = &self.ch[c];
        let ta = (i32::from(cn.att) - 64) * 75; // GS NRPN 어택·디케이·릴리스 (타임센트)
        let td = (i32::from(cn.dec) - 64) * 75;
        let tr = (i32::from(cn.rel) - 64) * 75;
        x.delay_n = tc_samples(i32::from(g[G_DELAY]));
        x.att_n = tc_samples(i32::from(g[G_ATTACK]) + ta);
        x.hold_n = tc_samples(i32::from(g[G_HOLD]));
        x.att_inc = (32767u32 << 15).checked_div(x.att_n).unwrap_or(0);
        x.eamp = 0;
        let dn = tc_samples(i32::from(g[G_DECAY]) + td);
        let rn = tc_samples(i32::from(g[G_RELEASE]) + tr);
        x.sus_cb = i32::from(g[G_SUSTAIN]).clamp(0, 1440);
        x.dec_rate = ((1000u32 << 8) / if dn != 0 { dn } else { 1 }) as i32 + 1;
        x.rel_rate = ((1000u32 << 8) / if rn != 0 { rn } else { 1 }) as i32 + 1;
        if x.rel_rate < 6 {
            x.rel_rate = 6;
        }
        x.est = 0;
        x.ecnt = 0;
        x.ecb = 0;
        x.excl = g[G_EXCL];
        self.v[xi] = x;
        if x.excl != 0 {
            // 같은 배타 묶음은 끊음 (하이햇 등)
            for i in 0..MAXV {
                let y = &mut self.v[i];
                if i != xi && y.on != 0 && y.kind == 2 && usize::from(y.chn) == c && y.excl == x.excl {
                    y.est = 5;
                    y.released = 1;
                    y.rel_rate = 2000 << 8 >> 7;
                }
            }
        }
    }

    /// `cache_get` 가 밀어낸 칸을 쓰는 이 인스턴스의 목소리를 끔 (음량 재기용 인스턴스는 C 처럼 건드리지 않음)
    fn sf_note_evictions(&mut self, sf: &SfData) {
        if self.sf_self_evict && sf.ev_any {
            let ev = sf.ev_new;
            self.sf_kill_evicted(sf.slot, &ev);
        }
    }

    pub(super) fn sf_note_on(&mut self, sf: &mut SfData, c: usize, key: i32, vel: i32) {
        let dr = (self.drum >> c) & 1 != 0; // 드럼 파트 (GS 리듬 파트 SysEx)
        let bank = if dr { 128 } else { i32::from(self.ch[c].bank) };
        let prog = i32::from(self.ch[c].prog);
        let mut pi = sf.find_preset(bank, prog);
        if pi < 0 && !dr && self.gs != 0 && (bank & 7) != 0 {
            pi = sf.find_preset(bank & !7, prog); // GS 변형 음색이 없으면 같은 무리의 윗 음색 → 아래에서 capital(뱅크 0)
        }
        if pi < 0 {
            pi = sf.find_preset(if dr { 128 } else { 0 }, if dr { 0 } else { prog });
        }
        if pi < 0 && !dr {
            pi = sf.find_preset(0, 0);
        }
        if pi < 0 {
            return;
        }
        let po = u64::from(sf.phdr.off) + pi as u64 * 38;
        let pb0 = sf.r16(po + 24);
        let pb1 = sf.r16(po + 38 + 24);
        let mut pglob = [0i16; G_N];
        pglob[G_KEYR] = (127 << 8) as i16;
        pglob[G_VELR] = (127 << 8) as i16;
        let mut z = pb0;
        while z < pb1 && z + 1 < sf.pbag.n {
            let zo = u64::from(sf.pbag.off) + u64::from(z) * 4;
            let g0 = sf.r16(zo);
            let g1 = sf.r16(zo + 4);
            let mut pz = pglob;
            let has_inst = g1 > g0 && sf.r16(u64::from(sf.pgen.off) + (u64::from(g1) - 1) * 4) as usize == G_INST;
            sf.apply_gens(sf.pgen, g0, g1, &mut pz);
            if !has_inst {
                if z == pb0 {
                    pglob = pz;
                }
                z += 1;
                continue;
            }
            if !in_range(pz[G_KEYR], key) || !in_range(pz[G_VELR], vel) {
                z += 1;
                continue;
            }
            let ii = u64::from(pz[G_INST] as u16);
            if ii + 1 >= u64::from(sf.inst.n) {
                z += 1;
                continue;
            }
            let io = u64::from(sf.inst.off) + ii * 22;
            let ib0 = sf.r16(io + 20);
            let ib1 = sf.r16(io + 22 + 20);
            let mut iglob = [0i16; G_N];
            inst_defaults(&mut iglob);
            let mut iz = ib0;
            while iz < ib1 && iz + 1 < sf.ibag.n {
                let bo = u64::from(sf.ibag.off) + u64::from(iz) * 4;
                let h0 = sf.r16(bo);
                let h1 = sf.r16(bo + 4);
                let mut g = iglob;
                let has_s = h1 > h0 && sf.r16(u64::from(sf.igen.off) + (u64::from(h1) - 1) * 4) as usize == G_SAMPLE;
                sf.apply_gens(sf.igen, h0, h1, &mut g);
                if !has_s {
                    if iz == ib0 {
                        iglob = g;
                    }
                    iz += 1;
                    continue;
                }
                if !in_range(g[G_KEYR], key) || !in_range(g[G_VELR], vel) {
                    iz += 1;
                    continue;
                }
                for k in 0..G_N {
                    // 프리셋 단계는 더함 (범위·번호류 빼고)
                    if k == G_KEYR
                        || k == G_VELR
                        || k == G_INST
                        || k == G_SAMPLE
                        || k == G_KEYNUM
                        || k == G_VEL
                        || k == G_ROOT
                        || k == G_MODES
                        || k == G_EXCL
                        || k == G_START
                        || k == G_END
                        || k == G_LSTART
                        || k == G_LEND
                        || k == G_STARTC
                        || k == G_ENDC
                        || k == G_LSTARTC
                        || k == G_LENDC
                    {
                        continue;
                    }
                    g[k] = g[k].wrapping_add(pz[k]);
                }
                self.sf_voice(sf, c, key, vel, &g);
                iz += 1;
            }
            z += 1;
        }
    }

    /// 칸 `sf` 에서 다른 인스턴스가 쓰던 밀려난 캐시 칸을 쓰는 목소리를 끌 때 쓰는 비트 (읽고 비움)
    pub(super) fn take_evictions(sf: &mut SfData) -> Option<[u32; EV_W]> {
        if !sf.ev_any {
            return None;
        }
        sf.ev_any = false;
        let ev = sf.ev_pend;
        sf.ev_pend = [0; EV_W];
        Some(ev)
    }
}

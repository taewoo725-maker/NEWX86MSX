// made in Kim.T.W. 수정일 : 2026-11-28
//! FM Towns 음원 칩 한 벌 — YM2612(OPN2) + DAC + RF5C68(PCM 8채널, 파형 RAM 64 KB) (장치 이관 2차 F1, 기획안 §8-18).
//! 정답지: 9.0.23 `src/fmtchip.c`·`fmtchip.h`. YM2612 의 FM 6채널은 이미 옮긴 [`crate::ym2608`] 의 FM 부분을 해상도 MIN 으로 그대로 쓴다
//! (OPN2 의 FM 은 OPNA 와 같은 연산자·LFO·채널 구조). 9.0.23 은 YM2608 해독기가 칩 밖 연결을 전역으로 기억해 `ym_enter`/`ym_leave` 로 잠깐 바꿔 끼웠지만,
//! 여기는 호출마다 [`Ym2608Iface`] 를 넘기는 구조라 아무것도 안 하는 연결을 그때그때 만들어 쓴다.

use crate::ym2608::{self, Ym2608, Ym2608Iface};
use msx_types::{Cycles, SAMPLE_RATE_HZ, Samples};

/// RF5C68 채널 하나 (9.0.23 `FmtRfCh`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RfCh {
    pub env: u8,
    pub pan: u8,
    pub start: u8,
    pub on: u8,
    pub step: u16,
    pub loop_: u16,
    pub addr: u32,
}

/// 아무것도 안 하는 칩 밖 연결 (9.0.23 `ym_if`: 타이머·바쁨·IRQ·외부 메모리 전부 없음)
struct Nop;

impl Ym2608Iface for Nop {
    fn set_timer(&mut self, _tnum: u32, _clocks: i32) {}
    fn ext_read(&mut self, _access: u8, _address: u32) -> u8 {
        0
    }
}

/// FM Towns 음원 칩 한 벌 (9.0.23 `FmtChip`)
#[derive(Debug)]
pub struct FmtChip {
    pub ym: Ym2608,
    pub rf: [RfCh; 8],
    /// RF5C68 파형 RAM 64 KB
    pub ram: [u8; 65536],
    /// 지금 고른 채널, 켜기
    pub rf_sel: u8,
    pub rf_ena: u8,
    /// 이 칩을 쓰는가 (클록이 0 이면 안 씀)
    pub ym_on: bool,
    pub rf_on: bool,
    /// YM2612 DAC (2Ah 값, 2Bh 비트 7, B6 좌우)
    pub dac_en: i32,
    pub dac_v: i32,
    pub dac_pan: i32,
    /// 48 kHz 한 표본마다 칩 표본 수 (16.16)
    pub ym_ratio: u32,
    pub ym_acc: u32,
    pub rf_ratio: u32,
    pub rf_acc: u32,
    pub rf_prev: [i32; 2],
    pub rf_cur: [i32; 2],
    pub ym_last: [i32; 2],
    /// YM2612 DAC 줄의 음량·끄기 (세부 믹서, 상태에는 안 적음. FM 은 [`Ym2608::lines`])
    pub dac_lines: crate::lines::Lines<1>,
    /// RF5C68 8 채널마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub rf_lines: crate::lines::Lines<8>,
}

impl Default for FmtChip {
    fn default() -> Self {
        Self::new()
    }
}

impl FmtChip {
    /// 칩 없음(`reset(0, 0)` 한 것과 같은 빈 상태). 큰 값(64 KB 이상)이라 기계 쪽은 영역 밖 메모리에 직접 둔다.
    pub fn new() -> Self {
        Self {
            ym: Ym2608::new(),
            rf: [RfCh::default(); 8],
            ram: [0; 65536],
            rf_sel: 0,
            rf_ena: 0,
            ym_on: false,
            rf_on: false,
            dac_en: 0,
            dac_v: 0,
            dac_pan: 3,
            ym_ratio: 0,
            ym_acc: 0,
            rf_ratio: 0,
            rf_acc: 0,
            rf_prev: [0; 2],
            rf_cur: [0; 2],
            ym_last: [0; 2],
            dac_lines: crate::lines::Lines::new(),
            rf_lines: crate::lines::Lines::new(),
        }
    }

    /// 9.0.23 `fmtchip_reset`: 전부 0 으로 되돌리고 칩을 켠다. 클록 0 = 그 칩 없음.
    /// YM2612 clock/48 · RF5C68 clock/384 가 칩 표본 속도 (48 kHz 한 표본당 칩 표본 수는 16.16 고정소수로 여기서 정함)
    pub fn reset(&mut self, ym_clock: u32, rf_clock: u32) {
        self.rf = [RfCh::default(); 8];
        self.ram.fill(0);
        (self.rf_sel, self.rf_ena) = (0, 0);
        (self.dac_en, self.dac_v) = (0, 0);
        (self.ym_acc, self.rf_acc) = (0, 0);
        (self.ym_ratio, self.rf_ratio) = (0, 0);
        (self.rf_prev, self.rf_cur, self.ym_last) = ([0; 2], [0; 2], [0; 2]);
        self.ym = Ym2608::new();
        self.ym_on = ym_clock != 0;
        self.rf_on = rf_clock != 0;
        self.dac_pan = 3;
        if self.ym_on {
            let mut io = Nop;
            self.ym.set_fidelity(ym2608::FIDELITY_MIN);
            self.ym.reset(&mut io);
            self.ym.write(&mut io, 0, 0x29);
            self.ym.write(&mut io, 1, 0x80); // OPNA 는 처음에 FM 3채널 — 6채널로
            for port in 0..2 {
                for r in 0xB4..=0xB6u8 {
                    // 좌우 둘 다
                    self.ym.write(&mut io, if port == 1 { 2 } else { 0 }, r);
                    self.ym.write(&mut io, if port == 1 { 3 } else { 1 }, 0xC0);
                }
            }
            // 몫은 u32::MAX / 48 × 65536 / 48000 이하라 u32 에 들어감
            self.ym_ratio = u32::try_from(((u64::from(ym_clock / 48)) << 16) / u64::from(SAMPLE_RATE_HZ)).unwrap_or(u32::MAX);
        }
        if self.rf_on {
            self.rf_ratio = u32::try_from(((u64::from(rf_clock / 384)) << 16) / u64::from(SAMPLE_RATE_HZ)).unwrap_or(u32::MAX);
        }
    }

    /// RF5C68 레지스터 0..8 (9.0.23 `fmtchip_rf_write` — 지금 고른 채널 `rf_sel` 에)
    pub fn rf_write(&mut self, reg: u32, v: u8) {
        let sel = usize::from(self.rf_sel);
        match reg & 15 {
            0 => self.rf[sel].env = v,
            1 => self.rf[sel].pan = v,
            2 => self.rf[sel].step = (self.rf[sel].step & 0xFF00) | u16::from(v),
            3 => self.rf[sel].step = (self.rf[sel].step & 0x00FF) | (u16::from(v) << 8),
            4 => self.rf[sel].loop_ = (self.rf[sel].loop_ & 0xFF00) | u16::from(v),
            5 => self.rf[sel].loop_ = (self.rf[sel].loop_ & 0x00FF) | (u16::from(v) << 8),
            6 => {
                let c = &mut self.rf[sel];
                c.start = v;
                if c.on == 0 {
                    c.addr = u32::from(v) << 19;
                }
            }
            7 => {
                self.rf_ena = (v >> 7) & 1;
                if v & 0x40 != 0 {
                    self.rf_sel = v & 7; // 비트 6 = 채널 고르기, 아니면 뱅크 고르기 (RAM 은 절대 번지로 쓰므로 뱅크는 안 씀)
                }
            }
            8 => {
                for (i, q) in self.rf.iter_mut().enumerate() {
                    q.on = u8::from((v >> i) & 1 == 0); // 비트가 1 = 그 채널 꺼짐
                    if q.on == 0 {
                        q.addr = u32::from(q.start) << 19; // 꺼진 채널은 시작 번지로 되돌림
                    }
                }
            }
            _ => {}
        }
    }

    fn rf_gen(&mut self) -> (i32, i32) {
        let (mut l, mut r) = (0i32, 0i32);
        if self.rf_ena != 0 {
            for i in 0..8 {
                let c = self.rf[i];
                if c.on == 0 {
                    continue;
                }
                let lv = i32::from(c.pan & 15) * i32::from(c.env);
                let rv = i32::from((c.pan >> 4) & 15) * i32::from(c.env);
                let mut s = self.ram[usize::try_from((c.addr >> 11) & 0xFFFF).unwrap_or(0)];
                if s == 0xFF {
                    let a = u32::from(c.loop_) << 11;
                    self.rf[i].addr = a;
                    s = self.ram[usize::try_from((a >> 11) & 0xFFFF).unwrap_or(0)];
                    if s == 0xFF {
                        continue;
                    }
                }
                self.rf[i].addr = self.rf[i].addr.wrapping_add(u32::from(c.step));
                let sv = i32::from(s & 0x7F);
                let a = self.rf_lines.gain(i, (sv * lv) >> 5);
                let b = self.rf_lines.gain(i, (sv * rv) >> 5);
                let sign = if s & 0x80 != 0 { 1 } else { -1 };
                l += a * sign;
                r += b * sign;
                if self.rf_lines.watching() {
                    self.rf_lines.tap(i, (a + b) / 2 * sign);
                }
            }
        }
        (l, r)
    }

    /// YM2612 쓰기 (`port` 0 = 파트 1, 1 = 파트 2) — DAC 규칙 포함 (9.0.23 `fmtchip_ym_write`)
    pub fn ym_write(&mut self, port: u8, reg: u8, v: u8) {
        let mut io = Nop;
        if port == 0 && reg == 0x2A {
            self.dac_v = i32::from(v);
            return;
        }
        if port == 0 && reg == 0x2B {
            let en = i32::from((v >> 7) & 1);
            if en != 0 && self.dac_en == 0 {
                // 6번 채널은 DAC 로 넘어가므로 FM 소리는 끔
                self.ym.write(&mut io, 0, 0x28);
                self.ym.write(&mut io, 1, 0x06);
            }
            self.dac_en = en;
            return;
        }
        if port == 0 && reg == 0x28 && (v & 7) == 6 && self.dac_en != 0 {
            return;
        }
        if port != 0 && reg == 0xB6 {
            self.dac_pan = i32::from((v >> 6) & 3);
        }
        self.ym.write(&mut io, if port != 0 { 2 } else { 0 }, reg);
        self.ym.write(&mut io, if port != 0 { 3 } else { 1 }, v);
    }

    /// DAC 해석 없이 칩에 그대로 (Makoto 포트로 온 YM2608 쓰기: 2Ah·2Bh 는 DAC 가 아님) (9.0.23 `fmtchip_ym_write_raw`)
    pub fn ym_write_raw(&mut self, port: u8, reg: u8, v: u8) {
        let mut io = Nop;
        self.ym.write(&mut io, if port != 0 { 2 } else { 0 }, reg);
        self.ym.write(&mut io, if port != 0 { 3 } else { 1 }, v);
    }

    /// 칩 포트 읽기 (`a` = 0..3: 상태·데이터. YM2608 해독기가 돌려주는 값 그대로)
    pub fn ym_read(&mut self, a: u32) -> u8 {
        let mut io = Nop;
        self.ym.read(&mut io, a & 3)
    }

    /// 48 kHz 한 표본 (칩 단위, 믹서 단위는 ×4) (9.0.23 `fmtchip_gen48`)
    pub fn gen48(&mut self) -> (i32, i32) {
        let (mut sl, mut sr) = (0i32, 0i32);
        if self.ym_on {
            self.ym_acc = self.ym_acc.wrapping_add(self.ym_ratio);
            let mut k = usize::try_from(self.ym_acc >> 16).unwrap_or(0);
            self.ym_acc &= 0xFFFF;
            if k != 0 {
                let (mut a, mut b) = (0i32, 0i32);
                k = k.min(32);
                let mut o = [[0i32; 3]; 32];
                let mut io = Nop;
                self.ym.generate(&mut io, &mut o[..k]);
                for s in &o[..k] {
                    a += s[0];
                    b += s[1];
                }
                // k 는 1~32
                let kd = i32::try_from(k).unwrap_or(1);
                self.ym_last = [a / kd, b / kd];
            }
            sl += self.ym_last[0];
            sr += self.ym_last[1];
            if self.dac_en != 0 {
                let d = self.dac_lines.gain(0, (self.dac_v - 128) * 64);
                if self.dac_lines.watching() {
                    self.dac_lines.tap(0, d);
                }
                if self.dac_pan & 2 != 0 {
                    sl += d;
                }
                if self.dac_pan & 1 != 0 {
                    sr += d;
                }
            }
        }
        if self.rf_on {
            self.rf_acc = self.rf_acc.wrapping_add(self.rf_ratio);
            while self.rf_acc >= 65536 {
                self.rf_acc -= 65536;
                self.rf_prev = self.rf_cur;
                let (l, r) = self.rf_gen();
                self.rf_cur = [l, r];
            }
            // 위 고리 뒤 rf_acc < 65536 이라 `rf_acc as i32` 와 같은 값
            let fr = i64::from(self.rf_acc);
            sl += (self.rf_prev[0] + ((i64::from(self.rf_cur[0] - self.rf_prev[0]) * fr / 65536) as i32)) / 2;
            sr += (self.rf_prev[1] + ((i64::from(self.rf_cur[1] - self.rf_prev[1]) * fr / 65536) as i32)) / 2;
        }
        (sl, sr)
    }
}

impl crate::state::Field for FmtChip {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        self.ym.st(v, "ym");
        for (i, c) in self.rf.iter_mut().enumerate() {
            let mut b = [0u8; 8];
            v.enter(crate::state::idx(i, &mut b));
            crate::st_fields!(v, c; env, pan, start, on, step, loop_, addr);
            v.leave();
        }
        crate::st_fields!(v, self; ram, rf_sel, rf_ena, ym_on, rf_on, dac_en, dac_v, dac_pan, ym_ratio, ym_acc, rf_ratio, rf_acc, rf_prev, rf_cur, ym_last);
        v.leave();
    }
}

/// 프레임당 48 kHz 칸 수 상한 (9.0.23 `MK_BUF`)
pub const BUF: usize = 1200;
/// YM2612 클록 (VGMPlay 가 FM Towns 곡을 Makoto 로 보낼 때 쓰는 값과 같음)
pub const YM_CLOCK: u32 = 8_000_000;
/// RF5C68 클록 (FM Towns 본체 값)
pub const RF_CLOCK: u32 = 12_500_000;

/// FM Towns 음원 MSX 포트 장치 (9.0.23 `FmtDev` 의 칩 쪽 — 곡 파일 버퍼(포트 1Eh·1Fh VGM 서비스)는 뒤로 미룸, 기획안 §8-18).
/// 18h·19h = YM2612 파트 1(주소·데이터), 1Ah·1Bh = 파트 2, 1Ch = RF5C68 색인, 1Dh = 데이터. 크기가 커서(칩 RAM 64 KB + 표본 칸) 기계 영역 밖에 따로 잡아 `Msx` 가 빌려 쓴다.
#[derive(Debug)]
pub struct FmtDev {
    pub c: FmtChip,
    pub rf_idx: u8,
    pub ym_addr: [u8; 2],
    /// RF5C68 파형 RAM 접근 번지 (색인 10h·11h, 12h 데이터를 읽고 쓸 때마다 +1)
    pub ram_ptr: u16,
    /// 이번 프레임에 만든 48 kHz 표본 수
    pub pos: usize,
    pub buf_l: [i16; BUF],
    pub buf_r: [i16; BUF],
}

impl Default for FmtDev {
    fn default() -> Self {
        Self::new()
    }
}

impl FmtDev {
    /// 켠 상태(= `msx_fmtown_enable(m, 1)`): 장치 변수 0, 칩 리셋
    pub fn new() -> Self {
        let mut d = Self { c: FmtChip::new(), rf_idx: 0, ym_addr: [0; 2], ram_ptr: 0, pos: 0, buf_l: [0; BUF], buf_r: [0; BUF] };
        d.reset();
        d
    }

    /// 켤 때·MSX 리셋 때 (9.0.23: `memset(fmd)` + 칩 리셋)
    pub fn reset(&mut self) {
        (self.rf_idx, self.ym_addr, self.ram_ptr, self.pos) = (0, [0; 2], 0, 0);
        self.buf_l.fill(0);
        self.buf_r.fill(0);
        self.c.reset(YM_CLOCK, RF_CLOCK);
    }

    /// 48 kHz 한 표본을 만들어 칸에 둠 (9.0.23 `fmtd_bin`: 믹서 단위 ×4, ±32767 포화)
    fn bin(&mut self) {
        let (l, r) = self.c.gen48();
        if self.pos < BUF {
            self.buf_l[self.pos] = crate::sat_i16(l * 4);
            self.buf_r[self.pos] = crate::sat_i16(r * 4);
            self.pos += 1;
        }
    }

    /// 지금 CPU 시각(프레임 시작부터 `el` 사이클)까지 표본을 만들어 둠 (9.0.23 `fmtd_sync` — 쓰기 전에 불러 DAC·PCM 시각이 맞게)
    pub fn sync(&mut self, el: Cycles) {
        // u32 를 넘는 표본 수는 어차피 BUF 에서 멈추므로 from_cycles 의 포화와 결과 같음
        let target = Samples::from_cycles(el, SAMPLE_RATE_HZ).len();
        while self.pos < target && self.pos < BUF {
            self.bin();
        }
    }

    /// 프레임 끝까지 만듦
    pub fn fill_to(&mut self, n: usize) {
        while self.pos < n && self.pos < BUF {
            self.bin();
        }
    }

    /// 포트 읽기 (9.0.23 `ior_fmtd`): `al` = Makoto 포트(14h~17h)로 들어온 것
    pub fn port_read(&mut self, p: u8, al: bool) -> u8 {
        let sel = if al { p & 3 } else { p & 7 };
        match sel {
            0..=3 => {
                if self.c.ym_on {
                    self.c.ym_read(u32::from(sel))
                } else {
                    0
                }
            }
            5 => match self.rf_idx {
                0x10 => self.ram_ptr.to_le_bytes()[0],
                0x11 => self.ram_ptr.to_le_bytes()[1],
                0x12 => {
                    let v = self.c.ram[usize::from(self.ram_ptr)];
                    self.ram_ptr = self.ram_ptr.wrapping_add(1);
                    v
                }
                _ => 0xFF,
            },
            _ => 0xFF,
        }
    }

    /// 포트 쓰기 (9.0.23 `iow_fmtd`)
    pub fn port_write(&mut self, p: u8, v: u8, al: bool) {
        let sel = if al { p & 3 } else { p & 7 };
        match sel {
            0 => self.ym_addr[0] = v, // YM2612 파트 1: 주소 18h, 데이터 19h
            1 => {
                if al {
                    self.c.ym_write_raw(0, self.ym_addr[0], v); // Makoto 포트로 온 것은 YM2608 쓰기 — 2Ah·2Bh 를 DAC 로 해석하지 않음
                } else {
                    self.c.ym_write(0, self.ym_addr[0], v);
                }
            }
            2 => self.ym_addr[1] = v, // 파트 2: 주소 1Ah, 데이터 1Bh
            3 => {
                if al {
                    self.c.ym_write_raw(1, self.ym_addr[1], v);
                } else {
                    self.c.ym_write(1, self.ym_addr[1], v);
                }
            }
            4 => self.rf_idx = v, // RF5C68: 색인 1Ch
            5 => match self.rf_idx {
                // 데이터 1Dh: 색인 0..8 = 칩 레지스터, 10h/11h = RAM 번지 낮은·높은, 12h = RAM 데이터(쓸 때마다 번지 +1)
                0..=8 => self.c.rf_write(u32::from(self.rf_idx), v),
                0x10 => self.ram_ptr = (self.ram_ptr & 0xFF00) | u16::from(v),
                0x11 => self.ram_ptr = (self.ram_ptr & 0x00FF) | (u16::from(v) << 8),
                0x12 => {
                    self.c.ram[usize::from(self.ram_ptr)] = v;
                    self.ram_ptr = self.ram_ptr.wrapping_add(1);
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// 기록 도구용: 상태를 정해진 바이트 순서로 `put` 에 넘긴다 (9.0.23 기록 도구의 ` | fmt ` 해시 칸과 같은 순서 — 순서가 곧 규격이라 바꾸지 말 것).
    /// RF5C68 채널 8 개(env·pan·start·on, step·loop 16 비트, addr 32 비트), 고른 채널·켜기·칩 켜짐 둘, DAC 셋(32 비트), 비율·누산 넷(32 비트), 보간 값 여섯(32 비트), 색인·YM 주소 둘·RAM 번지(16 비트), 파형 RAM
    pub fn trace_bytes(&self, mut put: impl FnMut(&[u8])) {
        for c in &self.c.rf {
            put(&[c.env, c.pan, c.start, c.on]);
            put(&c.step.to_le_bytes());
            put(&c.loop_.to_le_bytes());
            put(&c.addr.to_le_bytes());
        }
        put(&[self.c.rf_sel, self.c.rf_ena, u8::from(self.c.ym_on), u8::from(self.c.rf_on)]);
        for v in [self.c.dac_en, self.c.dac_v, self.c.dac_pan] {
            put(&v.to_le_bytes());
        }
        for v in [self.c.ym_ratio, self.c.ym_acc, self.c.rf_ratio, self.c.rf_acc] {
            put(&v.to_le_bytes());
        }
        for v in [self.c.rf_prev[0], self.c.rf_prev[1], self.c.rf_cur[0], self.c.rf_cur[1], self.c.ym_last[0], self.c.ym_last[1]] {
            put(&v.to_le_bytes());
        }
        put(&[self.rf_idx, self.ym_addr[0], self.ym_addr[1]]);
        put(&self.ram_ptr.to_le_bytes());
        put(&self.c.ram);
    }
}

impl crate::state::Field for FmtDev {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        self.c.st(v, "c");
        crate::st_fields!(v, self; rf_idx, ym_addr, ram_ptr, buf_l, buf_r);
        v.leave();
    }
}


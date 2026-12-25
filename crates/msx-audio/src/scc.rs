// made in Kim.T.W. 수정일 : 2026-12-25
//! 코나미 SCC·SCC-I 음원 — 2026-12-04 에 실제 칩의 움직임을 기준으로 다시 짬 (레지스터 배치는 9.0.23 `src/scc.c` 와 같음).
//!
//! 칩 모형: 채널마다 "파형 32칸 중 지금 칸"을 세는 계수기가 있고, `(주기+1)` 클록마다 한 칸 넘어간다.
//! - 계수기는 **채널을 꺼도 계속 돈다**. 켜기 레지스터(8Fh)는 소리를 내보낼지만 정한다.
//! - 주파수를 쓰면 지금 칸의 **처음부터 다시** 센다(칸 번호는 그대로). 변형 비트 5 면 0 번 칸부터.
//! - 주기 8 이하면 칸이 안 넘어가고 지금 칸 값에 멈춘다(음량 레지스터로 소리를 내는 샘플 재생이 이것을 씀).
//! - 채널 하나의 나가는 값 = `(파형 × 음량) >> 4` (아랫자리 버림), 5 채널을 더한다.
//!
//! 출력 샘플(48 kHz)마다 그 구간에 지나간 칸들의 넓이 평균(상자 필터)을 내고, 약한 저역 통과(약 13 kHz)로 마무리한다.
//! 레지스터를 쓰기 직전까지의 소리는 먼저 만들어 둔다([`Scc::render`]).

/// 한 프레임 버퍼 크기 (PSG 와 같음)
pub const BUF_MAX: usize = 1024;

use crate::lines::{Lines, Note, Voice, note_of};
use crate::psg::RATE;
use msx_types::MSX_CLOCK_HZ;

/// 파형 한 칸의 길이(위치의 소수부 16 비트)
const STEP: u32 = 0x1_0000;
/// 위치가 도는 범위: 32 칸
const WRAP: u32 = 32 * STEP - 1;

#[derive(Debug, Clone)]
pub struct Scc {
    pub wave: [[i8; 32]; 5],
    pub period: [u16; 5],
    pub vol: [u8; 5],
    pub enable: u8,
    pub deform: u8,
    /// 채널별 위치: 위 5 비트 = 칸 번호, 아래 16 비트 = 칸 안에서 지난 정도
    phase: [u32; 5],
    buf: [i16; BUF_MAX],
    pos: usize,
    lp: i32,
    /// 채널별 좌우 배치 (−100 왼쪽 … 100 오른쪽; [`Scc::set_stereo`] 가 정함 — 9.0.23 Yamanooto 의 `scc_set_stereo`)
    pub pan: [i8; 5],
    /// 좌우를 따로 만드는가 (`set_stereo` 뒤)
    pub st: bool,
    /// 좌우 이득(100 = 그대로)을 직접 정함 (Y8960 의 채널 좌우 — `st` 와 함께 씀). `None` 이면 `pan` 으로. 상태에는 안 적음
    pub gain: Option<[(i32, i32); 5]>,
    bufl: [i16; BUF_MAX],
    bufr: [i16; BUF_MAX],
    lpl: i32,
    lpr: i32,
    /// 줄마다 음량·끄기 (세부 믹서, 상태에는 안 적음)
    pub lines: Lines<5>,
}

impl Default for Scc {
    fn default() -> Self {
        Self::new()
    }
}

/// 약한 저역 통과 한 걸음 (계수 13/16). `state` 는 16 배 값
fn low_pass(state: &mut i32, x: i32) -> i16 {
    *state += (((x << 4) - *state) * 13) >> 4;
    crate::sat_i16(*state >> 4)
}

impl Scc {
    pub const fn new() -> Self {
        Self { wave: [[0; 32]; 5], period: [0; 5], vol: [0; 5], enable: 0, deform: 0, phase: [0; 5], buf: [0; BUF_MAX], pos: 0, lp: 0, pan: [0; 5], st: false, gain: None, bufl: [0; BUF_MAX], bufr: [0; BUF_MAX], lpl: 0, lpr: 0, lines: Lines::new() }
    }

    /// 전원 상태로 (좌우 배치도 지워짐 — Yamanooto 는 리셋 뒤 [`Scc::set_stereo`] 를 다시 부름)
    pub fn reset(&mut self) {
        *self = Self::new();
    }

    /// 5 채널을 가운데·왼쪽 67·오른쪽 67·왼쪽 67·오른쪽 67 로 펼침 (Yamanooto 의 채널별 좌우)
    pub fn set_stereo(&mut self) {
        self.pan = [0, -67, 67, -67, 67];
        self.st = true;
    }

    /// 출력 샘플 하나 동안 지나가는 거리(16.16 칸). 0 = 멈춤
    fn advance_per_sample(&self, c: usize) -> u32 {
        let mut p = u32::from(self.period[c]);
        if self.deform & 2 != 0 {
            p &= 0xFF; // 변형 비트 1: 주기 하위 8 비트만
        } else if self.deform & 1 != 0 {
            p >>= 8; // 비트 0: 위 4 비트만
        }
        if p <= 8 {
            return 0;
        }
        // p > 8 이라 몫은 최대 약 48만
        u32::try_from((MSX_CLOCK_HZ << 16) / ((u64::from(p) + 1) * RATE)).unwrap_or(u32::MAX)
    }

    /// 채널 `c` 의 `index` 칸에서 나가는 값: (파형 × 음량) >> 4
    #[inline]
    fn level(&self, c: usize, phase: u32) -> i32 {
        (i32::from(self.wave[c][((phase >> 16) & 31) as usize]) * i32::from(self.vol[c])) >> 4
    }

    /// 채널 `c` 를 거리 `n` 만큼 보내며 그 구간의 평균값을 낸다(16 배 눈금). `n == 0` 이면 지금 칸 값
    fn run_channel(&mut self, c: usize, n: u32) -> i32 {
        let mut p = self.phase[c];
        if n == 0 {
            return self.level(c, p) * 16;
        }
        let (mut left, mut area) = (n, 0i32);
        while left != 0 {
            let d = left.min(STEP - (p & (STEP - 1)));
            // level 은 −120..119, d 의 합은 n ≤ 약 49만 — i32 에 들어감
            area += self.level(c, p) * d as i32;
            p = p.wrapping_add(d);
            left -= d;
        }
        self.phase[c] = p & WRAP;
        // 16 배를 넘침 없이: 평균(몫)과 나머지를 나눠 곱한다
        let n = n as i32;
        (area / n) * 16 + (area % n) * 16 / n
    }

    /// 줄 `c` 의 지금 음
    pub fn line_voice(&self, c: usize) -> (Voice, Note) {
        let c = c.min(4);
        let p = u64::from(self.period[c]);
        let note = if self.enable & (1 << c) == 0 || self.vol[c] == 0 || p <= 8 { Note::Off } else { note_of(MSX_CLOCK_HZ * 1000 / (32 * (p + 1))) };
        (Voice::Wave, note)
    }

    /// 이번 프레임 버퍼를 `upto` 샘플까지 채움
    pub fn render(&mut self, upto: usize) {
        let upto = upto.min(BUF_MAX);
        if self.pos >= upto {
            return;
        }
        let inc: [u32; 5] = core::array::from_fn(|c| self.advance_per_sample(c));
        // 좌우 이득(100 = 그대로)
        let gain: [(i32, i32); 5] = self.gain.unwrap_or_else(|| {
            core::array::from_fn(|c| {
                let p = i32::from(self.pan[c]);
                (100 - p.max(0), 100 + p.min(0))
            })
        });
        for i in self.pos..upto {
            let (mut sum, mut sl, mut sr) = (0i32, 0i32, 0i32);
            for c in 0..5 {
                let x = self.run_channel(c, inc[c]); // 꺼진 채널도 계수기는 돈다
                if self.enable & (1 << c) == 0 {
                    if self.lines.watching() {
                        self.lines.tap(c, 0);
                    }
                    continue;
                }
                let x = self.lines.gain(c, x);
                if self.lines.watching() {
                    self.lines.tap(c, x * 8);
                }
                sum += x;
                if self.st {
                    sl += x * gain[c].0 / 100;
                    sr += x * gain[c].1 / 100;
                }
            }
            if self.st {
                self.bufl[i] = low_pass(&mut self.lpl, sl);
                self.bufr[i] = low_pass(&mut self.lpr, sr);
            }
            self.buf[i] = low_pass(&mut self.lp, sum);
        }
        self.pos = upto;
    }

    /// 나머지를 만들고 `n` 샘플을 `out` 에 더한 뒤 다음 프레임 준비. `vol` = 0~100 %
    pub fn mix(&mut self, out: &mut [i16], n: usize, vol: i32) {
        self.render(n);
        let n = n.min(BUF_MAX).min(out.len());
        // 프레임 끝의 켜기 값으로 거르면 안 됨: 그때 꺼져 있어도 앞부분에는 소리가 있음 (9.0.23 `scc_mix` 의 오류 — 파형을 바꾸려고 잠깐 끈 순간에
        // 프레임이 끝나면 한 프레임이 통째로 빠져 "났다 안 났다" 함). 꺼진 구간은 버퍼가 이미 0 이라 그냥 더해도 된다
        if vol > 0 {
            for (o, &b) in out[..n].iter_mut().zip(&self.buf[..n]) {
                *o = crate::sat_i16(i32::from(*o) + i32::from(b) * 2 * vol / 100); // 5 채널 최대 약 ±19000
            }
        }
        self.pos = 0;
    }

    /// [`Scc::mix`] + 좌우(`lout`·`rout` 를 **덮어씀**). `set_stereo` 뒤에만 의미 있음
    pub fn mix_st(&mut self, out: &mut [i16], lout: &mut [i16], rout: &mut [i16], n: usize, vol: i32) {
        self.render(n);
        let n = n.min(BUF_MAX).min(out.len()).min(lout.len()).min(rout.len());
        let on = vol > 0;
        for i in 0..n {
            let l = if on { i32::from(self.bufl[i]) * 2 * vol / 100 } else { 0 };
            let r = if on { i32::from(self.bufr[i]) * 2 * vol / 100 } else { 0 };
            lout[i] = crate::sat_i16(l);
            rout[i] = crate::sat_i16(r);
        }
        self.mix(out, n, vol);
    }

    /// 변형 비트 6·7: 파형 쓰기 금지 (진짜 SCC)
    fn read_only(&self, ch: u8) -> bool {
        let m = self.deform & 0xC0;
        m == 0x40 || m == 0xC0 || (m == 0x80 && ch >= 3)
    }

    /// 주기·음량·켜기 레지스터 16 칸 (SCC 는 80h~9Fh, SCC-I 는 A0h~BFh)
    fn write_control(&mut self, r: u8, v: u8) {
        match r {
            0..=9 => {
                let ch = usize::from(r >> 1);
                self.period[ch] = if r & 1 != 0 { (self.period[ch] & 0x0FF) | (u16::from(v & 0x0F) << 8) } else { (self.period[ch] & 0xF00) | u16::from(v) };
                // 지금 칸을 처음부터 다시 센다. 변형 비트 5 면 파형 처음부터
                self.phase[ch] &= !(STEP - 1);
                if self.deform & 0x20 != 0 {
                    self.phase[ch] = 0;
                }
            }
            10..=14 => self.vol[usize::from(r - 10)] = v & 0x0F,
            _ => self.enable = v & 0x1F,
        }
    }

    /// SCC 모드 쓰기 (`off` = 주소 & 0xFF, 9800h 기준)
    pub fn write(&mut self, off: u8, v: u8) {
        match off {
            0x00..=0x7F => {
                let (ch, i) = (off >> 5, usize::from(off & 31));
                if !self.read_only(ch) {
                    self.wave[usize::from(ch)][i] = v.cast_signed();
                    if ch == 3 {
                        self.wave[4][i] = v.cast_signed(); // 채널 5 는 채널 4 의 파형을 같이 씀
                    }
                }
            }
            0x80..=0x9F => self.write_control(off & 0x0F, v),
            0xE0..=0xFF => self.deform = v,
            _ => {}
        }
    }

    /// SCC 모드 읽기
    pub fn read(&self, off: u8) -> u8 {
        match off {
            0x00..=0x7F => self.wave[usize::from(off >> 5)][usize::from(off & 31)].cast_unsigned(),
            0xA0..=0xBF => self.wave[4][usize::from(off & 31)].cast_unsigned(),
            _ => 0xFF,
        }
    }

    /// SCC-I 모드 쓰기 (`off` = 주소 & 0xFF, B800h 기준): 채널 5 도 자기 파형
    pub fn write_plus(&mut self, off: u8, v: u8) {
        match off {
            0x00..=0x9F => {
                if self.deform & 0x40 == 0 {
                    self.wave[usize::from(off >> 5)][usize::from(off & 31)] = v.cast_signed();
                }
            }
            0xA0..=0xBF => self.write_control(off & 0x0F, v),
            0xC0..=0xDF => self.deform = v,
            _ => {}
        }
    }

    /// SCC-I 모드 읽기
    pub fn read_plus(&self, off: u8) -> u8 {
        if off < 0xA0 { self.wave[usize::from(off >> 5)][usize::from(off & 31)].cast_unsigned() } else { 0xFF }
    }
}

impl crate::state::Field for Scc {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; wave, period, vol, enable, deform, phase, buf, pos, lp);
        v.leave();
    }
}


// made in Kim.T.W. 수정일 : 2026-12-25
//! 칩 안의 소리 줄(채널)마다 음량·끄기·혼자 듣기와, 세부 믹서 창이 보는 파형·최대값.
//!
//! - 설정은 그 칩 안에 둔다: 카트리지를 빼거나 바꾸면 칩과 함께 사라져 엉뚱한 칩에 남지 않는다. 상태 파일에는 넣지 않는다.
//! - 모두 켜짐·음량 100 이면 [`Lines::gain`] 은 값을 그대로 돌려준다 (소리가 비트까지 같음).
//! - 파형·최대값은 [`Lines::watch`] 가 켜진 동안만 모은다 (창이 닫혀 있으면 갈림 하나뿐).

/// 파형 칸 수
pub const WAVE: usize = 96;
/// 파형 한 칸 = 칩 표본 몇 개
const DECIM: u8 = 3;
/// 파형·최대값의 눈금: 이 값이 "가득"
pub const FULL: i32 = 16384;

/// 혼자 듣기 값의 맨 위 비트: "혼자 듣기 중인데 이 묶음에서는 아무도 안 들림" (줄 번호로는 안 씀)
pub const NOBODY: u32 = 1 << 31;

/// 줄 `N` 개 (31 개까지)
#[derive(Clone)]
pub struct Lines<const N: usize> {
    vol: [u8; N],
    off: u32,
    solo: u32,
    /// 실제로 곱하는 음량 (끄기·혼자 듣기를 반영)
    eff: [u8; N],
    cut: bool,
    watch: bool,
    at: [u8; N],
    skip: [u8; N],
    peak: [u16; N],
    wave: [[i16; WAVE]; N],
}

impl<const N: usize> Default for Lines<N> {
    fn default() -> Self {
        Self::new()
    }
}

// 기계 상태 비교(저장·불러오기 시험)에는 설정만 — 파형은 보는 동안의 일시 값
impl<const N: usize> core::fmt::Debug for Lines<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Lines(off={:x}, solo={:x})", self.off, self.solo)
    }
}

impl<const N: usize> Lines<N> {
    pub const fn new() -> Self {
        Self { vol: [100; N], off: 0, solo: 0, eff: [100; N], cut: false, watch: false, at: [0; N], skip: [0; N], peak: [0; N], wave: [[0; WAVE]; N] }
    }

    /// 처음 상태 (모두 켜짐·100, 보기 끔)
    pub const fn clear(&mut self) {
        *self = Self::new();
    }

    fn update(&mut self) {
        let mut cut = false;
        for i in 0..N {
            let bit = 1u32 << i;
            let heard = if self.solo != 0 { self.solo & bit != 0 } else { self.off & bit == 0 };
            self.eff[i] = if heard { self.vol[i] } else { 0 };
            cut |= self.eff[i] != 100;
        }
        self.cut = cut;
    }

    pub fn vol(&self, i: usize) -> u8 {
        self.vol.get(i).copied().unwrap_or(100)
    }

    /// 줄 `i` 가 지금 들리는가 (끄기·혼자 듣기 반영)
    pub fn heard(&self, i: usize) -> bool {
        let bit = 1u32 << i;
        if self.solo != 0 { self.solo & bit != 0 } else { self.off & bit == 0 }
    }

    /// 줄 `i` 를 꺼 두었는가 (혼자 듣기와 무관 — 저장하는 값)
    pub fn muted(&self, i: usize) -> bool {
        self.off & (1u32 << i) != 0
    }

    pub fn set_vol(&mut self, i: usize, v: u8) {
        if let Some(x) = self.vol.get_mut(i) {
            *x = v.min(100);
            self.update();
        }
    }

    pub fn set_off(&mut self, mask: u32, off: bool) {
        if off {
            self.off |= mask;
        } else {
            self.off &= !mask;
        }
        self.update();
    }

    /// 혼자 듣기 줄들 (0 = 혼자 듣기 없음)
    pub fn set_solo(&mut self, mask: u32) {
        self.solo = mask;
        self.update();
    }

    pub fn solo(&self) -> u32 {
        self.solo
    }

    /// 끄기·혼자 듣기를 모두 풂 (음량은 그대로)
    pub fn all_on(&mut self) {
        (self.off, self.solo) = (0, 0);
        self.update();
    }

    /// 하나라도 100 이 아닌가 (칩이 "조용해서 쉼" 판단을 거르지 않은 값으로 해야 함)
    #[inline(always)]
    pub fn cut(&self) -> bool {
        self.cut
    }

    #[inline(always)]
    pub fn watching(&self) -> bool {
        self.watch
    }

    pub fn set_watch(&mut self, on: bool) {
        if on != self.watch {
            self.watch = on;
            (self.at, self.skip, self.peak, self.wave) = ([0; N], [0; N], [0; N], [[0; WAVE]; N]);
        }
    }

    /// 줄 `i` 의 값에 음량을 곱함
    #[inline(always)]
    pub fn gain(&self, i: usize, v: i32) -> i32 {
        if self.cut { v * i32::from(self.eff[i]) / 100 } else { v }
    }

    /// 보는 중일 때 표본 하나를 모음 (`v` = [`FULL`] 눈금, 음량을 곱한 뒤의 값)
    #[inline]
    pub fn tap(&mut self, i: usize, v: i32) {
        let a = v.unsigned_abs().min(65535) as u16;
        self.peak[i] = self.peak[i].max(a);
        if self.skip[i] == 0 {
            let at = usize::from(self.at[i]) % WAVE;
            self.wave[i][at] = crate::sat_i16(v);
            self.at[i] = ((at + 1) % WAVE) as u8;
        }
        self.skip[i] = (self.skip[i] + 1) % DECIM;
    }

    /// 마지막으로 읽은 뒤의 최대 크기 (읽으면 0)
    pub fn take_peak(&mut self, i: usize) -> u16 {
        self.peak.get_mut(i).map_or(0, core::mem::take)
    }

    /// 파형을 오래된 것부터 `out` 에
    pub fn wave(&self, i: usize, out: &mut [i16; WAVE]) {
        let at = usize::from(self.at[i]) % WAVE;
        out[..WAVE - at].copy_from_slice(&self.wave[i][at..]);
        out[WAVE - at..].copy_from_slice(&self.wave[i][..at]);
    }
}

/// 지금 울리는 음
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Note {
    #[default]
    Off,
    /// MIDI 번호 (69 = A4)
    Midi(u8),
    /// 잡음만
    Noise,
    /// 리듬: 비트 0 BD · 1 SD · 2 TOM · 3 CYM · 4 HH
    Drums(u8),
    /// 음이름이 없는 소리 (PCM·ADPCM 재생 중)
    Play,
    /// 북 채널 (MIDI 10번)
    Perc,
}

/// 줄의 악기·종류
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Voice {
    #[default]
    None,
    Tone,
    Noise,
    ToneNoise,
    Envelope,
    Wave,
    /// YM2413 음색 번호 0~15
    Inst(u8),
    /// Y8960 OPLL-EX 뱅크 음색 (뱅크 1~3, 번호)
    Bank(u8, u8),
    Rhythm,
    /// OPL 이어 붙이기: 0 = FM, 1 = 더하기
    Fm(u8),
    /// OPM 알고리즘 0~7
    Alg(u8),
    Adpcm,
    Pcm,
    /// MoonSound 웨이브 번호
    Sample(u16),
    /// MIDI 음색 번호 (0~127)
    Program(u8),
    /// MIDI 10번 (타악)
    Percussion,
    /// MoonSound FM 4연산자의 둘째 자리 (소리는 첫째 줄에서 남)
    Pair,
    /// 받는 음원이 없음 (MIDI 믹서의 받는 채널)
    NotHeard,
}

/// 진동수(1/1000 Hz) → 가장 가까운 MIDI 번호. 0 이하·범위 밖이면 [`Note::Off`]
pub fn note_of(mhz: u64) -> Note {
    /// C4(60) 보다 반음의 절반 낮은 곳부터 반음씩의 경계 (1/1000 Hz)
    const EDGE: [u64; 13] = [254_178, 269_292, 285_305, 302_270, 320_244, 339_286, 359_461, 380_836, 403_482, 427_474, 452_893, 479_823, 508_355];
    if !(4_000..=20_000_000).contains(&mhz) {
        return Note::Off;
    }
    let (mut f, mut base) = (mhz, 60i32);
    while f < EDGE[0] {
        (f, base) = (f * 2, base - 12);
    }
    while f >= EDGE[12] {
        (f, base) = (f / 2, base + 12);
    }
    let k = EDGE[1..].iter().position(|&e| f < e).unwrap_or(11) as i32;
    Note::Midi((base + k).clamp(0, 127) as u8)
}

/// 크기가 다른 [`Lines`] 를 같이 다루는 길 (세부 믹서)
pub trait LineStore {
    /// 처음 상태로 (모두 켜짐·100, 보기 끔)
    fn clear(&mut self);
    fn vol(&self, i: usize) -> u8;
    fn heard(&self, i: usize) -> bool;
    fn set_vol(&mut self, i: usize, v: u8);
    fn muted(&self, i: usize) -> bool;
    fn set_off(&mut self, mask: u32, off: bool);
    fn solo(&self) -> u32;
    fn set_solo(&mut self, mask: u32);
    fn set_watch(&mut self, on: bool);
    fn take_peak(&mut self, i: usize) -> u16;
    fn wave(&self, i: usize, out: &mut [i16; WAVE]);
}

impl<const N: usize> LineStore for Lines<N> {
    fn clear(&mut self) {
        Lines::clear(self);
    }
    fn vol(&self, i: usize) -> u8 {
        Lines::vol(self, i)
    }
    fn heard(&self, i: usize) -> bool {
        Lines::heard(self, i)
    }
    fn set_vol(&mut self, i: usize, v: u8) {
        Lines::set_vol(self, i, v);
    }
    fn muted(&self, i: usize) -> bool {
        Lines::muted(self, i)
    }
    fn set_off(&mut self, mask: u32, off: bool) {
        Lines::set_off(self, mask, off);
    }
    fn solo(&self) -> u32 {
        Lines::solo(self)
    }
    fn set_solo(&mut self, mask: u32) {
        Lines::set_solo(self, mask);
    }
    fn set_watch(&mut self, on: bool) {
        Lines::set_watch(self, on);
    }
    fn take_peak(&mut self, i: usize) -> u16 {
        Lines::take_peak(self, i)
    }
    fn wave(&self, i: usize, out: &mut [i16; WAVE]) {
        Lines::wave(self, i, out);
    }
}


// made in Kim.T.W. 수정일 : 2026-12-16
//! 롬 음원의 제 표본률 → 48 kHz 변환기 (SC-55 66207·64000 Hz 를 내리고, SC-88·SC-8820·SC-8850 32000 Hz 를 올림).
//!
//! 예전에는 이웃한 두 표본을 선을 그어 이었다(선형 보간). 그러면 내릴 때는 24 kHz 위 소리가 접혀 들리는 소리(앨리어싱)로,
//! 올릴 때는 16 kHz 위에 거울 소리(이미징)로 남는다. Nuked-SC55-P256 은 Speex 변환기를 쓴다.
//! 여기서는 Kaiser 창을 씌운 sinc 를 [`TAPS`] 칸·[`PHASES`] 단계 표로 만들어(다상 FIR) 두 이웃 단계 사이를 다시 선으로 잇는다.
//!
//! - 정수 계산만 한다(표 i16 Q15, 합은 i64) — 어느 PC 에서나 결과가 비트까지 같다.
//! - 표는 미리 만들어 코드에 넣어 두었다(`resample_tab.rs`, 표본률 66207·64000·32000). UEFI 판은 부동소수점을 소프트웨어로 해서
//!   켤 때 만들면 수백 ms 걸릴 수 있다(CLAUDE.md 1번) — 그래서 켤 때는 표를 고르기만 한다. 만드는 식은 시험(`tables_match_generator`)이 지킨다.
//! - 표본을 꺼내는 박자(`frac`·`step`)는 예전 그대로다 — 음원이 도는 걸음 수·MIDI 시각이 바뀌지 않는다. 바뀌는 것은 표본을 잇는 방법뿐.
//! - 늦음: [`TAPS`]/2 표본(SC-55 약 0.73 ms, 32 kHz 음원 약 1.5 ms). 계산량: 음원 하나에 코어의 약 0.4 % (개발 PC).
//! - 값이 모두 0 인 상태가 그대로 "빈 변환기"다(`Sc55::init_zeroed` 처럼 0 으로 채운 자리에 그대로 둘 수 있음). [`Resampler::design`] 이 표를 고른다.
//!   표가 없는 표본률이면 예전처럼 선형 보간으로 잇는다.

#[path = "resample_tab.rs"]
mod tab;

/// 표 한 줄의 칸 수 (창 너비, 들어오는 표본 기준). 2026-12-16 48 → 96: 48 칸이면 넘어가는 띠가 약 3.4 kHz 라
/// 32 kHz 음원의 14~16 kHz 가 88emu(MameHq)보다 7~28 dB 덜 나왔다 — 96 칸이면 −6 dB 점이 약 15.1 kHz
pub const TAPS: usize = 96;
/// 한 표본 사이를 나눈 단계 수 (`frac` 의 위 8 비트)
pub const PHASES: usize = 256;

/// `표[단계][칸]` — 단계 [`PHASES`] 는 다음 표본의 단계 0 과 같은 자리(이웃 단계 사이 잇기용)
pub type Table = [[i16; TAPS]; PHASES + 1];

/// 48 kHz 변환기 하나 (스테레오)
pub struct Resampler {
    /// 지난 표본들 (같은 값을 두 번 적어 창이 늘 한 덩어리로 보이게)
    hl: [i32; 2 * TAPS],
    hr: [i32; 2 * TAPS],
    /// 가장 새 표본 자리
    pos: usize,
    /// 고른 표: 0 = 없음(선형 보간), 1 = 66207 Hz, 2 = 64000 Hz, 3 = 32000 Hz
    which: u8,
}

impl Default for Resampler {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Resampler {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Resampler").field("which", &self.which).finish_non_exhaustive()
    }
}

impl Resampler {
    /// 빈 변환기 (모두 0 — 표 없음)
    pub const fn new() -> Self {
        Self { hl: [0; 2 * TAPS], hr: [0; 2 * TAPS], pos: 0, which: 0 }
    }

    /// 입력 표본률 `in_hz` 에 맞는 표를 고르고 지난 표본을 비운다 (계산 없음). 표가 없는 표본률이면 선형 보간.
    pub fn design(&mut self, in_hz: u32) {
        self.clear();
        self.which = match in_hz {
            66_207 => 1,
            64_000 => 2,
            32_000 => 3,
            _ => 0,
        };
    }

    fn table(&self) -> Option<&'static Table> {
        match self.which {
            1 => Some(&tab::T66207),
            2 => Some(&tab::T64000),
            3 => Some(&tab::T32000),
            _ => None,
        }
    }

    /// 지난 표본을 비운다 (표는 그대로)
    pub fn clear(&mut self) {
        self.hl = [0; 2 * TAPS];
        self.hr = [0; 2 * TAPS];
        self.pos = 0;
    }

    /// 들어오는 표본 하나
    #[inline]
    pub fn push(&mut self, l: i32, r: i32) {
        self.pos = if self.pos + 1 >= TAPS { 0 } else { self.pos + 1 };
        self.hl[self.pos] = l;
        self.hl[self.pos + TAPS] = l;
        self.hr[self.pos] = r;
        self.hr[self.pos + TAPS] = r;
    }

    /// 나가는 표본 하나: `frac` = 가장 새 두 표본 사이 자리(16.16 의 아래 16 비트, 예전 선형 보간의 `f` 와 같은 뜻).
    /// 실제로는 [`TAPS`]/2 - 1 표본 앞의 자리를 낸다(늦음). 값은 ±32767 로 자른다.
    #[inline]
    pub fn out(&self, frac: u32) -> (i32, i32) {
        let s = self.pos + 1;
        let Some(t) = self.table() else {
            // 표 없음: 예전 선형 보간 (가장 새 두 표본 사이)
            let f = i64::from(frac & 0xffff);
            let (pl, cl) = (i64::from(self.hl[s + TAPS - 2]), i64::from(self.hl[s + TAPS - 1]));
            let (pr, cr) = (i64::from(self.hr[s + TAPS - 2]), i64::from(self.hr[s + TAPS - 1]));
            return ((pl + (((cl - pl) * f) >> 16)) as i32, (pr + (((cr - pr) * f) >> 16)) as i32);
        };
        let p = ((frac >> 8) as usize).min(PHASES - 1);
        let w = i64::from(frac & 0xff);
        let (a, b) = (&t[p], &t[p + 1]);
        let (wl, wr) = (&self.hl[s..s + TAPS], &self.hr[s..s + TAPS]);
        let (mut la, mut lb, mut ra, mut rb) = (0i64, 0i64, 0i64, 0i64);
        for i in 0..TAPS {
            let (ca, cb) = (i64::from(a[i]), i64::from(b[i]));
            let (xl, xr) = (i64::from(wl[i]), i64::from(wr[i]));
            la += xl * ca;
            lb += xl * cb;
            ra += xr * ca;
            rb += xr * cb;
        }
        let l = la + (((lb - la) * w) >> 8);
        let r = ra + (((rb - ra) * w) >> 8);
        (((l + (1 << 14)) >> 15).clamp(-32767, 32767) as i32, ((r + (1 << 14)) >> 15).clamp(-32767, 32767) as i32)
    }
}


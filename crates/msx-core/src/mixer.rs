// made in Kim.T.W. 수정일 : 2026-12-12
//! 믹서 — MSX 와 따로 있는 기계 (마스터님 2026-12-12 "믹서도 MSX 와 관계없는 기계, 소리를 받아서 처리하는 것").
//!
//! 음원 쪽(MSX 음원들, MIDI 기기들)은 한 프레임 소리를 **채널 입력판** [`ChanIn`] 에 담기만 한다.
//! 믹서([`mix_down`])는 입력판 여러 장을 받아 더하고, 채널별 계기 값을 내고, 16비트로 자른다.
//! 이 파일은 MSX 기계(`msx.rs`)를 모른다 — 채널은 번호(`0..N`)로만 다룬다.
//!
//! 셈은 예전 한 함수 섞기(9.0.23 `msx_run_frame` 끝의 ADDC·ADDC_STEREO)와 같다: 정수 더하기라 판을 나눠 담아 나중에 더해도 비트까지 같다.

use msx_audio::psg::FRAME_MAX;

/// 채널 입력판 한 장: 한 프레임의 합(모노)·왼쪽·오른쪽(채널 좌우 이득을 곱한 뒤)과 채널별 최대 진폭.
pub struct ChanIn<const N: usize> {
    /// 이 프레임 표본 수
    pub n: usize,
    m: [i32; FRAME_MAX],
    l: [i32; FRAME_MAX],
    r: [i32; FRAME_MAX],
    /// 채널별 최대 진폭 (이 판에 담은 채널만)
    pub lv: [u16; N],
    gl: [i32; N],
    gr: [i32; N],
}

impl<const N: usize> ChanIn<N> {
    /// 빈 판. `pan` = 채널별 좌우 (−100 왼쪽 … 100 오른쪽) — 9.0.23: gl = 256·(100 − max(p,0))/100, gr = 256·(100 + min(p,0))/100
    pub fn new(pan: &[i8; N], n: usize) -> Self {
        let mut gl = [256i32; N];
        let mut gr = [256i32; N];
        for c in 0..N {
            let p = i32::from(pan[c]).clamp(-100, 100);
            gl[c] = 256 * (100 - p.max(0)) / 100;
            gr[c] = 256 * (100 + p.min(0)) / 100;
        }
        Self { n: n.min(FRAME_MAX), m: [0; FRAME_MAX], l: [0; FRAME_MAX], r: [0; FRAME_MAX], lv: [0; N], gl, gr }
    }

    /// 모노 음원 표본 하나 (9.0.23 ADDC): 합은 그대로, 왼쪽·오른쪽은 채널 이득을 곱해 더함. 팬 0 이면 `v·256 >> 8 == v`
    #[inline(always)]
    pub fn mono(&mut self, i: usize, v: i32, c: usize) {
        self.m[i] += v;
        self.l[i] += (v * self.gl[c]) >> 8;
        self.r[i] += (v * self.gr[c]) >> 8;
        self.meter(v, c);
    }

    /// 자체 좌우가 있는 음원 표본 하나 (9.0.23 ADDC_STEREO): 합·계기는 `m`, 좌우는 각자 값에 채널 이득
    #[inline(always)]
    pub fn stereo(&mut self, i: usize, m: i32, l: i32, r: i32, c: usize) {
        self.m[i] += m;
        self.l[i] += (l * self.gl[c]) >> 8;
        self.r[i] += (r * self.gr[c]) >> 8;
        self.meter(m, c);
    }

    #[inline(always)]
    fn meter(&mut self, v: i32, c: usize) {
        let a = v.unsigned_abs().min(65535) as u16;
        if a > self.lv[c] {
            self.lv[c] = a;
        }
    }
}

impl<const N: usize> core::fmt::Debug for ChanIn<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "ChanIn({})", self.n) // 매 프레임 다시 채우는 값이라 기계 상태 비교에는 표본 수만
    }
}

/// 믹서가 내보내는 한 프레임 (자르기 전 넓은 값은 출력단이 직류를 먼저 빼고 자르려고 씀)
pub struct MixOut<'o, const N: usize> {
    pub mono: &'o mut [i16],
    pub l: &'o mut [i16],
    pub r: &'o mut [i16],
    pub wide_l: &'o mut [i32],
    pub wide_r: &'o mut [i32],
    pub lvl: &'o mut [u16; N],
}

/// 믹서: 입력판들을 더해 `n` 표본을 내보낸다 (넘치는 값은 16비트로 자름). 계기는 판마다 잰 채널별 최대의 최대
pub fn mix_down<const N: usize>(ins: &[&ChanIn<N>], n: usize, o: MixOut<'_, N>) {
    let n = n.min(FRAME_MAX);
    for i in 0..n {
        let (mut m, mut l, mut r) = (0i32, 0i32, 0i32);
        for p in ins {
            if i < p.n {
                (m, l, r) = (m + p.m[i], l + p.l[i], r + p.r[i]);
            }
        }
        o.mono[i] = m.clamp(-32768, 32767) as i16;
        o.l[i] = l.clamp(-32768, 32767) as i16;
        o.r[i] = r.clamp(-32768, 32767) as i16;
        o.wide_l[i] = l;
        o.wide_r[i] = r;
    }
    let mut lv = [0u16; N];
    for p in ins {
        for (d, &s) in lv.iter_mut().zip(&p.lv) {
            *d = (*d).max(s);
        }
    }
    *o.lvl = lv;
}


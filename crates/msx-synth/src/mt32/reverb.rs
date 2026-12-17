// made in Kim.T.W. 수정일 : 2026-11-28
//! BOSS 리버브 칩 (`BReverbModel.cpp`, 정수 표본 `IntSample`, `MT32EMU_BOSS_REVERB_PRECISE_MODE = 0`).
//!
//! C 는 방식(룸·홀·플레이트·탭 딜레이)마다 모델 객체를 따로 두고 한 번에 하나만 열어 쓴다. 여기서는 열린 모델 하나의
//! 상태(`Reverb`)만 두고, 열 때 방식·계수 묶음(MT-32 호환 / CM-32L·LAPC-I)을 고른다 — 열 때마다 지연선을 0으로 비우는 것도 같다.
//! 실수 표본 방식(`FloatSample`)은 옮기지 않았다.

pub fn clip_sample_ex(v: i32) -> i16 {
    if (-0x8000..=0x7FFF).contains(&v) {
        v as i16
    } else {
        ((v >> 31) ^ 0x7FFF) as i16
    }
}

const PROCESS_DELAY: u32 = 1;
const MODE_3_ADDITIONAL_DELAY: u32 = 1;
const MODE_3_FEEDBACK_DELAY: u32 = 1;

/// 방식 하나의 계수 (`BReverbSettings`)
#[derive(Clone, Copy)]
struct Settings {
    allpass_sizes: &'static [u32],
    comb_sizes: &'static [u32],
    out_l: &'static [u32],
    out_r: &'static [u32],
    filter_factors: &'static [u8],
    feedback_factors: &'static [u8],
    dry_amps: &'static [u8],
    wet_levels: &'static [u8],
    lpf_amp: u8,
}

// 아래 표는 BReverbModel.cpp 의 MODE_n_* 배열 값 그대로 (PROCESS_DELAY 등은 계산해 넣음)
static CM_M0_ALLPASSES: [u32; 3] = [994, 729, 78];
static CM_M0_COMBS: [u32; 4] = [706, 2349, 2839, 3632];
static CM_M0_OUTL: [u32; 3] = [2349, 141, 1960];
static CM_M0_OUTR: [u32; 3] = [1174, 1570, 145];
static CM_M0_COMB_FACTOR: [u8; 4] = [160, 96, 96, 96];
static CM_M0_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152];
static CM_M0_DRY_AMP: [u8; 8] = [160, 160, 160, 160, 176, 176, 176, 208];
static CM_M0_WET_AMP: [u8; 8] = [16, 48, 80, 112, 144, 192, 240, 240];
static CM_M1_ALLPASSES: [u32; 3] = [1324, 809, 176];
static CM_M1_COMBS: [u32; 4] = [962, 2619, 3545, 4519];
static CM_M1_OUTL: [u32; 3] = [2618, 1760, 4518];
static CM_M1_OUTR: [u32; 3] = [1300, 3532, 2274];
static CM_M1_COMB_FACTOR: [u8; 4] = [128, 96, 96, 96];
static CM_M1_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 40, 72, 96, 112, 120, 128, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152];
static CM_M1_DRY_AMP: [u8; 8] = [160, 160, 176, 176, 176, 176, 176, 224];
static CM_M1_WET_AMP: [u8; 8] = [16, 48, 80, 112, 144, 192, 240, 240];
static CM_M2_ALLPASSES: [u32; 3] = [969, 644, 157];
static CM_M2_COMBS: [u32; 4] = [117, 2259, 2839, 3539];
static CM_M2_OUTL: [u32; 3] = [2259, 718, 1769];
static CM_M2_OUTR: [u32; 3] = [1136, 2128, 1];
static CM_M2_COMB_FACTOR: [u8; 4] = [0, 32, 32, 32];
static CM_M2_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 48, 88, 120, 136, 160, 184, 192, 208, 48, 88, 120, 136, 160, 184, 192, 208, 48, 88, 120, 136, 160, 184, 192, 208];
static CM_M2_DRY_AMP: [u8; 8] = [160, 160, 176, 176, 176, 176, 192, 224];
static CM_M2_WET_AMP: [u8; 8] = [16, 48, 80, 112, 144, 192, 240, 240];
static CM_M3_DELAY: [u32; 1] = [16003];
static CM_M3_OUTL: [u32; 8] = [400, 624, 960, 1488, 2256, 3472, 5280, 8000];
static CM_M3_OUTR: [u32; 8] = [800, 1248, 1920, 2976, 4512, 6944, 10560, 16000];
static CM_M3_COMB_FACTOR: [u8; 1] = [104];
static CM_M3_COMB_FEEDBACK: [u8; 2] = [104, 96];
static CM_M3_DRY_AMP: [u8; 16] = [32, 80, 80, 80, 80, 80, 80, 80, 32, 80, 80, 80, 80, 80, 80, 80];
static CM_M3_WET_AMP: [u8; 8] = [24, 24, 40, 64, 96, 128, 168, 248];
static CM_M0_LPF_AMP: u8 = 0x60;
static CM_M1_LPF_AMP: u8 = 0x60;
static CM_M2_LPF_AMP: u8 = 0x80;
static MT_M0_ALLPASSES: [u32; 3] = [994, 729, 78];
static MT_M0_COMBS: [u32; 4] = [576, 2040, 2752, 3629];
static MT_M0_OUTL: [u32; 3] = [2040, 687, 1814];
static MT_M0_OUTR: [u32; 3] = [1019, 2072, 1];
static MT_M0_COMB_FACTOR: [u8; 4] = [176, 96, 96, 96];
static MT_M0_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 40, 72, 96, 112, 120, 128, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152];
static MT_M0_DRY_AMP: [u8; 8] = [128, 128, 128, 128, 128, 128, 128, 128];
static MT_M0_WET_AMP: [u8; 8] = [16, 32, 48, 64, 80, 112, 160, 224];
static MT_M1_ALLPASSES: [u32; 3] = [1324, 809, 176];
static MT_M1_COMBS: [u32; 4] = [962, 2619, 3545, 4519];
static MT_M1_OUTL: [u32; 3] = [2618, 1760, 4518];
static MT_M1_OUTR: [u32; 3] = [1300, 3532, 2274];
static MT_M1_COMB_FACTOR: [u8; 4] = [144, 96, 96, 96];
static MT_M1_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 40, 72, 96, 112, 120, 128, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152];
static MT_M1_DRY_AMP: [u8; 8] = [128, 128, 128, 128, 128, 128, 128, 128];
static MT_M1_WET_AMP: [u8; 8] = [16, 32, 48, 64, 80, 112, 160, 224];
static MT_M2_ALLPASSES: [u32; 3] = [969, 644, 157];
static MT_M2_COMBS: [u32; 4] = [117, 2259, 2839, 3539];
static MT_M2_OUTL: [u32; 3] = [2259, 718, 1769];
static MT_M2_OUTR: [u32; 3] = [1136, 2128, 1];
static MT_M2_COMB_FACTOR: [u8; 4] = [0, 96, 96, 96];
static MT_M2_COMB_FEEDBACK: [u8; 32] = [0, 0, 0, 0, 0, 0, 0, 0, 40, 72, 96, 112, 120, 128, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152, 40, 72, 96, 120, 128, 136, 144, 152];
static MT_M2_DRY_AMP: [u8; 8] = [128, 128, 128, 128, 128, 128, 128, 128];
static MT_M2_WET_AMP: [u8; 8] = [16, 32, 48, 64, 80, 112, 160, 224];
static MT_M3_DELAY: [u32; 1] = [16003];
static MT_M3_OUTL: [u32; 8] = [400, 624, 960, 1488, 2256, 3472, 5280, 8000];
static MT_M3_OUTR: [u32; 8] = [800, 1248, 1920, 2976, 4512, 6944, 10560, 16000];
static MT_M3_COMB_FACTOR: [u8; 1] = [104];
static MT_M3_COMB_FEEDBACK: [u8; 2] = [104, 96];
static MT_M3_DRY_AMP: [u8; 16] = [16, 16, 32, 32, 32, 32, 32, 32, 16, 32, 32, 16, 32, 16, 32, 16];
static MT_M3_WET_AMP: [u8; 8] = [8, 24, 40, 64, 96, 128, 168, 248];
static MT_M0_LPF_AMP: u8 = 0x80;
static MT_M1_LPF_AMP: u8 = 0x80;
static MT_M2_LPF_AMP: u8 = 0x80;

fn settings(mode: u8, mt32_compatible: bool) -> Settings {
    macro_rules! s {
        ($ap:expr, $c:expr, $l:expr, $r:expr, $ff:expr, $fb:expr, $d:expr, $w:expr, $lpf:expr) => {
            Settings {
                allpass_sizes: &$ap,
                comb_sizes: &$c,
                out_l: &$l,
                out_r: &$r,
                filter_factors: &$ff,
                feedback_factors: &$fb,
                dry_amps: &$d,
                wet_levels: &$w,
                lpf_amp: $lpf,
            }
        };
    }
    static NO_ALLPASS: [u32; 0] = [];
    match (mt32_compatible, mode) {
        (false, 0) => s!(CM_M0_ALLPASSES, CM_M0_COMBS, CM_M0_OUTL, CM_M0_OUTR, CM_M0_COMB_FACTOR, CM_M0_COMB_FEEDBACK, CM_M0_DRY_AMP, CM_M0_WET_AMP, CM_M0_LPF_AMP),
        (false, 1) => s!(CM_M1_ALLPASSES, CM_M1_COMBS, CM_M1_OUTL, CM_M1_OUTR, CM_M1_COMB_FACTOR, CM_M1_COMB_FEEDBACK, CM_M1_DRY_AMP, CM_M1_WET_AMP, CM_M1_LPF_AMP),
        (false, 2) => s!(CM_M2_ALLPASSES, CM_M2_COMBS, CM_M2_OUTL, CM_M2_OUTR, CM_M2_COMB_FACTOR, CM_M2_COMB_FEEDBACK, CM_M2_DRY_AMP, CM_M2_WET_AMP, CM_M2_LPF_AMP),
        (false, _) => s!(NO_ALLPASS, CM_M3_DELAY, CM_M3_OUTL, CM_M3_OUTR, CM_M3_COMB_FACTOR, CM_M3_COMB_FEEDBACK, CM_M3_DRY_AMP, CM_M3_WET_AMP, 0),
        (true, 0) => s!(MT_M0_ALLPASSES, MT_M0_COMBS, MT_M0_OUTL, MT_M0_OUTR, MT_M0_COMB_FACTOR, MT_M0_COMB_FEEDBACK, MT_M0_DRY_AMP, MT_M0_WET_AMP, MT_M0_LPF_AMP),
        (true, 1) => s!(MT_M1_ALLPASSES, MT_M1_COMBS, MT_M1_OUTL, MT_M1_OUTR, MT_M1_COMB_FACTOR, MT_M1_COMB_FEEDBACK, MT_M1_DRY_AMP, MT_M1_WET_AMP, MT_M1_LPF_AMP),
        (true, 2) => s!(MT_M2_ALLPASSES, MT_M2_COMBS, MT_M2_OUTL, MT_M2_OUTR, MT_M2_COMB_FACTOR, MT_M2_COMB_FEEDBACK, MT_M2_DRY_AMP, MT_M2_WET_AMP, MT_M2_LPF_AMP),
        (true, _) => s!(NO_ALLPASS, MT_M3_DELAY, MT_M3_OUTL, MT_M3_OUTR, MT_M3_COMB_FACTOR, MT_M3_COMB_FEEDBACK, MT_M3_DRY_AMP, MT_M3_WET_AMP, 0),
    }
}

/// 모든 방식 중 지연선 표본 수 합이 가장 큰 것: 룸/홀/플레이트 ≤ 13954, 탭 딜레이 16003
const REV_BUF: usize = 16003;
const SAMPLE_VALUE_THRESHOLD: i16 = 8;

/// 열려 있는 리버브 모델 하나 (`BReverbModelImpl<IntSample>`)
pub struct Reverb {
    open: bool,
    mode: u8,
    mt32_compatible: bool,
    buf: [i16; REV_BUF],
    // 지연선: 올패스 3 + 콤브 4 (탭 딜레이는 콤브 1)
    ap_off: [usize; 3],
    ap_size: [u32; 3],
    ap_index: [u32; 3],
    comb_off: [usize; 4],
    comb_size: [u32; 4],
    comb_index: [u32; 4],
    comb_filter_factor: [u8; 4],
    comb_feedback_factor: [u8; 4],
    lpf_amp: u8,
    tap_out_l: u32,
    tap_out_r: u32,
    dry_amp: u8,
    wet_level: u8,
}

#[inline]
fn weird_mul(sample: i16, add_mask: u8) -> i16 {
    ((i32::from(sample) * i32::from(add_mask)) >> 8) as i16
}

#[inline]
fn mix_combs(out1: i16, out2: i16, out3: i16) -> i16 {
    let (o1, o2, o3) = (i32::from(out1), i32::from(out2), i32::from(out3));
    clip_sample_ex(o1 + (o1 >> 1) + o2 + (o2 >> 1) + o3)
}

impl Reverb {
    pub const fn new() -> Self {
        Reverb {
            open: false,
            mode: 0,
            mt32_compatible: false,
            buf: [0; REV_BUF],
            ap_off: [0; 3],
            ap_size: [0; 3],
            ap_index: [0; 3],
            comb_off: [0; 4],
            comb_size: [0; 4],
            comb_index: [0; 4],
            comb_filter_factor: [0; 4],
            comb_feedback_factor: [0; 4],
            lpf_amp: 0,
            tap_out_l: 0,
            tap_out_r: 0,
            dry_amp: 0,
            wet_level: 0,
        }
    }

    fn st(&self) -> Settings {
        settings(self.mode, self.mt32_compatible)
    }

    fn tap_delay_mode(&self) -> bool {
        self.mode == 3
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// `open()`: 새로 만들어 0 으로 채운 지연선
    pub fn open(&mut self, mode: u8, mt32_compatible: bool) {
        self.mode = mode;
        self.mt32_compatible = mt32_compatible;
        let s = self.st();
        let mut off = 0usize;
        for i in 0..s.allpass_sizes.len() {
            self.ap_off[i] = off;
            self.ap_size[i] = s.allpass_sizes[i];
            self.ap_index[i] = 0;
            off += s.allpass_sizes[i] as usize;
        }
        for i in 0..s.comb_sizes.len() {
            self.comb_off[i] = off;
            self.comb_size[i] = s.comb_sizes[i];
            self.comb_index[i] = 0;
            self.comb_filter_factor[i] = s.filter_factors[i];
            off += s.comb_sizes[i] as usize;
        }
        self.lpf_amp = s.lpf_amp;
        self.comb_feedback_factor = [0; 4];
        self.tap_out_l = 0;
        self.tap_out_r = 0;
        self.dry_amp = 0;
        self.wet_level = 0;
        for v in self.buf[..off].iter_mut() {
            *v = 0;
        }
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }

    pub fn set_parameters(&mut self, time: u8, level: u8) {
        if !self.open {
            return;
        }
        let level = level & 7;
        let time = time & 7;
        let s = self.st();
        if self.tap_delay_mode() {
            self.tap_out_l = s.out_l[usize::from(time)];
            self.tap_out_r = s.out_r[usize::from(time & 7)];
            self.comb_feedback_factor[0] = s.feedback_factors[if level < 3 || time < 6 { 0 } else { 1 }];
        } else {
            for i in 1..s.comb_sizes.len() {
                self.comb_feedback_factor[i] = s.feedback_factors[(i << 3) + usize::from(time)];
            }
        }
        if time == 0 && level == 0 {
            self.dry_amp = 0;
            self.wet_level = 0;
        } else {
            if self.tap_delay_mode() && (time == 0 || (time == 1 && level == 1)) {
                self.dry_amp = s.dry_amps[usize::from(level) + 8];
            } else {
                self.dry_amp = s.dry_amps[usize::from(level)];
            }
            self.wet_level = s.wet_levels[usize::from(level)];
        }
    }

    fn ring_is_empty(&self, off: usize, size: u32) -> bool {
        for v in &self.buf[off..off + size as usize] {
            if *v < -SAMPLE_VALUE_THRESHOLD || *v > SAMPLE_VALUE_THRESHOLD {
                return false;
            }
        }
        true
    }

    pub fn is_active(&self) -> bool {
        if !self.open {
            return false;
        }
        let s = self.st();
        for i in 0..s.allpass_sizes.len() {
            if !self.ring_is_empty(self.ap_off[i], self.ap_size[i]) {
                return true;
            }
        }
        for i in 0..s.comb_sizes.len() {
            if !self.ring_is_empty(self.comb_off[i], self.comb_size[i]) {
                return true;
            }
        }
        false
    }

    #[inline]
    fn comb_next(&mut self, i: usize) -> i16 {
        self.comb_index[i] += 1;
        if self.comb_index[i] >= self.comb_size[i] {
            self.comb_index[i] = 0;
        }
        self.buf[self.comb_off[i] + self.comb_index[i] as usize]
    }

    #[inline]
    fn comb_get_output_at(&self, i: usize, out_index: u32) -> i16 {
        let size = self.comb_size[i];
        self.buf[self.comb_off[i] + ((size + self.comb_index[i] - out_index) % size) as usize]
    }

    #[inline]
    fn comb_process(&mut self, i: usize, input: i16) {
        let at = self.comb_off[i] + self.comb_index[i] as usize;
        let last = self.buf[at];
        let nx = self.comb_next(i);
        let filter_in = (i32::from(input) + i32::from(weird_mul(nx, self.comb_feedback_factor[i]))) as i16;
        let at = self.comb_off[i] + self.comb_index[i] as usize;
        self.buf[at] = (i32::from(weird_mul(last, self.comb_filter_factor[i])) - i32::from(filter_in)) as i16;
    }

    #[inline]
    fn delay_with_lpf_process(&mut self, input: i16) {
        let at = self.comb_off[0] + self.comb_index[0] as usize;
        let last = self.buf[at];
        self.comb_next(0);
        let lpf_out = (i32::from(weird_mul(last, self.comb_filter_factor[0])) + i32::from(input)) as i16;
        let at = self.comb_off[0] + self.comb_index[0] as usize;
        self.buf[at] = weird_mul(lpf_out, self.lpf_amp);
    }

    #[inline]
    fn tap_delay_process(&mut self, input: i16) {
        let at = self.comb_off[0] + self.comb_index[0] as usize;
        let last = self.buf[at];
        self.comb_next(0);
        let fb = self.comb_get_output_at(0, self.tap_out_r + MODE_3_FEEDBACK_DELAY);
        let filter_in = (i32::from(input) + i32::from(weird_mul(fb, self.comb_feedback_factor[0]))) as i16;
        let at = self.comb_off[0] + self.comb_index[0] as usize;
        self.buf[at] = (i32::from(weird_mul(last, self.comb_filter_factor[0])) - i32::from(filter_in)) as i16;
    }

    #[inline]
    fn allpass_process(&mut self, i: usize, input: i16) -> i16 {
        self.ap_index[i] += 1;
        if self.ap_index[i] >= self.ap_size[i] {
            self.ap_index[i] = 0;
        }
        let at = self.ap_off[i] + self.ap_index[i] as usize;
        let buffer_out = self.buf[at];
        self.buf[at] = (i32::from(input) - i32::from(buffer_out >> 1)) as i16;
        (i32::from(buffer_out) + i32::from(self.buf[at] >> 1)) as i16
    }

    /// `process()`: 건조 신호(왼·오)를 받아 젖은 신호를 만든다. 닫혀 있으면 0 으로 채운다.
    pub fn process(&mut self, in_left: &[i16], in_right: &[i16], out_left: &mut [i16], out_right: &mut [i16], num_samples: usize) {
        if !self.open {
            for v in out_left[..num_samples].iter_mut() {
                *v = 0;
            }
            for v in out_right[..num_samples].iter_mut() {
                *v = 0;
            }
            return;
        }
        let s = self.st();
        let tap = self.tap_delay_mode();
        for n in 0..num_samples {
            let mut dry: i16 = if tap {
                (i32::from(in_left[n] >> 1) + i32::from(in_right[n] >> 1)) as i16
            } else {
                (i32::from(in_left[n] >> 2) + i32::from(in_right[n] >> 2)) as i16
            };
            dry = weird_mul(dry, self.dry_amp);
            if tap {
                self.tap_delay_process(dry);
                let l = self.comb_get_output_at(0, self.tap_out_l + PROCESS_DELAY + MODE_3_ADDITIONAL_DELAY);
                out_left[n] = weird_mul(l, self.wet_level);
                let r = self.comb_get_output_at(0, self.tap_out_r + PROCESS_DELAY + MODE_3_ADDITIONAL_DELAY);
                out_right[n] = weird_mul(r, self.wet_level);
            } else {
                let mut link = self.comb_get_output_at(0, s.comb_sizes[0] - 1);
                self.delay_with_lpf_process(dry);
                link = self.allpass_process(0, link);
                link = self.allpass_process(1, link);
                link = self.allpass_process(2, link);
                let out_l1 = self.comb_get_output_at(1, s.out_l[0] - 1);
                self.comb_process(1, link);
                self.comb_process(2, link);
                self.comb_process(3, link);
                let out_l2 = self.comb_get_output_at(2, s.out_l[1]);
                let out_l3 = self.comb_get_output_at(3, s.out_l[2]);
                let out_sample = mix_combs(out_l1, out_l2, out_l3);
                out_left[n] = weird_mul(out_sample, self.wet_level);
                let out_r1 = self.comb_get_output_at(1, s.out_r[0]);
                let out_r2 = self.comb_get_output_at(2, s.out_r[1]);
                let out_r3 = self.comb_get_output_at(3, s.out_r[2]);
                let out_sample = mix_combs(out_r1, out_r2, out_r3);
                out_right[n] = weird_mul(out_sample, self.wet_level);
            }
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

// made in Kim.T.W. 수정일 : 2026-12-25
//! HRA! 의 Y8960 사운드 카트리지: SSG 2개, OPLL-EX, OPL2 + ADPCM, OPM, SCC, turbo R PCM, 1비트 소리, MSX-TIMER 4개, 디지털 믹서, System Controller.
//!
//! 사양 = 공개 문서(<https://github.com/hra1129/Y8960_Cartridge> 의 응용 설명서·readme·스킬 문서). 회로(RTL) 코드는 옮기지 않았고 모호한 동작만 확인했다.
//! 음원 계산은 이 프로그램의 칩 코어(`msx-audio`)를 다시 쓴다. 카트리지의 뱅크·SRAM 배치는 [`crate::cart`], 버스 연결은 [`crate::msx`].
//!
//! 시간: 레지스터를 만지기 전에 늘 [`Y8960::render`] 로 지금 시각까지의 48 kHz 소리를 만들어 둔다(OPL2 의 타이머·ADPCM 도 그때 진행).
//! 소리 없는 칩은 계산하지 않는다(일꾼이 적은 PC 를 위해).

use crate::opl::Opl;
use crate::opll::Opll;
use crate::psg::{FRAME_MAX, Psg};
use crate::scc::Scc;
use crate::ym64::Ym64;
use msx_types::{Cycles, MSX_CLOCK_HZ, SAMPLE_RATE_HZ};

/// CPU 쪽 SRAM (BIOS 128 KiB + RAM 128 KiB). ADPCM 전용 256 KiB 는 OPL2 칩 안
pub const SRAM_SIZE: usize = 256 * 1024;
/// BIOS ROM 자리 (BANK#0~15)
pub const BIOS_SIZE: usize = 128 * 1024;
/// SCC 레지스터가 되는 뱅크 번호
pub const SCC_BANK: u8 = 63;

const RATE: u32 = SAMPLE_RATE_HZ;
const CLOCK: u32 = MSX_CLOCK_HZ as u32;
const T_PER_SAMPLE_FP: u64 = MSX_CLOCK_HZ * 65_536 / SAMPLE_RATE_HZ as u64;
/// 15.7 kHz 한 번 = 한 줄 = CPU 228 T
const PCM_TICK: u64 = 228;
/// 이만큼(칩 표본) 이어서 0 이면 그 칩 계산을 쉼
const QUIET: u32 = 8192;
/// 1비트 소리의 높이 (본체 키 클릭과 같은 크기)
const CLICK: i32 = 3000;
/// 믹서 그룹 음량 칸
const V_SSG: usize = 0;
const V_OPLL: usize = 1;
const V_OPL: usize = 2;
const V_SCC: usize = 3;
const V_OPM: usize = 4;
const V_MASTER: usize = 5;

/// 사인 (const 계산용, 0 ~ π/2)
const fn sin_q(x: f64) -> f64 {
    let x2 = x * x;
    x * (1.0 - x2 / 6.0 * (1.0 - x2 / 20.0 * (1.0 - x2 / 42.0 * (1.0 - x2 / 72.0 * (1.0 - x2 / 110.0)))))
}

/// 같은 크기(equal power) 좌우: `PAN_TABLE[p]` = 오른쪽 이득(256 = 가운데일 때 그대로), 왼쪽은 `PAN_TABLE[256 - p]`. p: 1 = 왼쪽 끝, 128 = 가운데, 255 = 오른쪽 끝
const PAN_TABLE: [u16; 256] = {
    let mut t = [0u16; 256];
    let mut p = 1;
    while p < 256 {
        let a = (p - 1) as f64 / 254.0 * core::f64::consts::FRAC_PI_2;
        t[p] = (sin_q(a) * 362.038_67 + 0.5) as u16;
        p += 1;
    }
    t
};

/// 팬 값 → (왼쪽, 오른쪽) 이득 (256 = 1). 0 은 1 과 같음
fn pan_gain(p: u8) -> (i32, i32) {
    let p = usize::from(p.max(1));
    (i32::from(PAN_TABLE[256 - p]), i32::from(PAN_TABLE[p]))
}

/// 낮은 칩 주파수의 표본을 48 kHz 로: 앞뒤 두 값을 곧게 이음
#[derive(Clone, Copy, Default)]
struct Lerp {
    acc: u32,
    prev: [i32; 2],
    last: [i32; 2],
    quiet: u32,
}

impl Lerp {
    const fn asleep() -> Self {
        Self { acc: 0, prev: [0; 2], last: [0; 2], quiet: QUIET }
    }

    /// 48 kHz 표본 하나만큼 칩(`rate` Hz)을 돌려 (왼, 오른) 을 낸다
    #[inline]
    fn step(&mut self, rate: u32, mut chip: impl FnMut() -> (i32, i32)) -> (i32, i32) {
        self.acc += rate;
        while self.acc >= RATE {
            self.acc -= RATE;
            self.prev = self.last;
            let (l, r) = chip();
            self.last = [l, r];
            self.quiet = if l == 0 && r == 0 { self.quiet.saturating_add(1) } else { 0 };
        }
        let f = (self.acc >> 5) as i32;
        let at = |i: usize| self.prev[i] + (self.last[i] - self.prev[i]) * f / 1500;
        (at(0), at(1))
    }

    fn stop(&mut self) {
        self.prev = [0; 2];
        self.last = [0; 2];
    }

    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; acc, prev, last, quiet);
        v.leave();
    }
}

/// Y8960 의 칩 바깥과 작은 칩들. 크기가 있어 껍데기가 메모리를 잡아 빌려 준다
pub struct Y8960Core {
    // ---- 기종 내장판
    /// 본체에 붙박인 칩 (기종 FPGA MSX turbo R) — [`crate::msx::enable_y8960`] 이 정함. 리셋해도 남고 상태에는 안 적음.
    /// A4h·A5h 를 받지 않고, A0h·A1h 로는 SSG1(00h~0Fh)을 쓰지 않으며, 7Ch·7Dh 는 I/O Enabler 없이 받음(본체 OPLL 대신)
    pub(crate) builtin: bool,
    /// 내장판: 마지막 A0h 값 — 포트 A1h·A2h 는 본체 PSG 와 이 번호 하나를 같이 봄 (MMIO 7FF0h 의 번호와 따로)
    io_sel: u8,
    /// FM-PAC 이 꽂혀 있음 (7Ch·7Dh 를 쓸 때마다 기계가 정함, 상태에는 안 적음) — 그때 내장판은 Enabler 를 켜야만 I/O 를 받음
    pub(crate) fmpac: bool,
    // ---- I/O 켜기·음량
    /// 7FF6h (b0 = OPLL)
    en1: u8,
    /// 7FFFh (b0 = OPL2, b1 = SSG, b2 = OPM, b4 = OPL2 를 C2h·C3h 로, b7 = 타이머)
    en2: u8,
    vol: [u8; 6],
    // ---- System Controller
    sys_on: bool,
    sys_sel: bool,
    sys_func: bool,
    // ---- SSG 2개
    pub(crate) ssg: [Psg; 2],
    ssg_sel: u8,
    ssg_gain: [u8; 6],
    ssg_pan: [u8; 6],
    ssg_frac: u32,
    // ---- OPLL-EX
    pub(crate) opll: Opll,
    opll_adr: u8,
    opll_bank: [u8; 9],
    opll_pan: [u8; 9],
    opll_s: Lerp,
    // ---- OPL2 (칩은 밖에서 빌림)
    opl_adr: u8,
    opl_pan: [u8; 10],
    opl_s: Lerp,
    // ---- OPM
    pub(crate) opm: Ym64,
    opm_adr: u8,
    opm_t: u64,
    opm_s: Lerp,
    // ---- SCC
    pub(crate) scc: Scc,
    scc_pan: [u8; 5],
    /// 이번 프레임에 SCC 를 만든 적이 있음
    scc_live: bool,
    // ---- MSX-TIMER
    tm_index: u8,
    tm_sel: u8,
    tm_mode: [u8; 4],
    tm_count: [u8; 4],
    tm_run: [bool; 4],
    tm_flag: [bool; 4],
    /// 타이머 클록(CPU × 12 = 42.95 MHz) 수
    tm_cnt: [u64; 4],
    tm_t: u64,
    // ---- PCM·1비트
    pcm_da: u8,
    pcm_out: u8,
    /// BUFF = 1: 다음 15.7 kHz 때 나갈 값 (`pcm_at` = 0 이면 없음)
    pcm_next: u8,
    pcm_at: u64,
    pcm_ctrl: u8,
    pcm_ref: u64,
    pcm_hold: u8,
    onebit: bool,
    /// 지금 표본 구간의 (PCM + 1비트) 넓이·그 끝 시각
    dac_area: i64,
    dac_t: u64,
    dac_from: u64,
    /// 1비트 직류 빼기
    bit_x: i32,
    bit_y: i32,
    // ---- 소리
    /// 다음 표본의 CPU 시각 (16.16)
    next_fp: u64,
    /// 이번 프레임 표본 (믹서 앞)
    pub out_l: [i32; FRAME_MAX],
    pub out_r: [i32; FRAME_MAX],
    /// 내장판의 OPLL-EX 만 따로 (믹서의 MSX-MUSIC 칸으로 감 — `out_l`·`out_r` 에는 안 들어감)
    pub(crate) mus_l: [i32; FRAME_MAX],
    pub(crate) mus_r: [i32; FRAME_MAX],
    pub n: usize,
    /// turbo R PCM 줄의 음량·끄기 (세부 믹서, 상태에는 안 적음. SSG·FM·SCC 는 칩마다)
    pub(crate) pcm_lines: msx_audio::lines::Lines<1>,
    /// ADPCM 줄 — OPL2 와 다른 탭이라 따로 (OPL2 의 혼자 듣기가 ADPCM 을 끄지 않게)
    pub(crate) adpcm_lines: msx_audio::lines::Lines<1>,
}

impl Y8960Core {
    pub fn new() -> Self {
        let mut c = Self {
            builtin: false,
            io_sel: 0,
            fmpac: false,
            en1: 0,
            en2: 0,
            vol: [128; 6],
            sys_on: false,
            sys_sel: false,
            sys_func: false,
            ssg: [Psg::new(), Psg::new()],
            ssg_sel: 0,
            ssg_gain: [128; 6],
            ssg_pan: [128; 6],
            ssg_frac: 0,
            opll: Opll::new(CLOCK, CLOCK / 72),
            opll_adr: 0,
            opll_bank: [0; 9],
            opll_pan: [128; 9],
            opll_s: Lerp::asleep(),
            opl_adr: 0,
            opl_pan: [128; 10],
            opl_s: Lerp::asleep(),
            opm: Ym64::new(false),
            opm_adr: 0,
            opm_t: 0,
            opm_s: Lerp::asleep(),
            scc: Scc::new(),
            scc_pan: [128; 5],
            scc_live: false,
            tm_index: 0,
            tm_sel: 0,
            tm_mode: [0; 4],
            tm_count: [0; 4],
            tm_run: [false; 4],
            tm_flag: [false; 4],
            tm_cnt: [0; 4],
            tm_t: 0,
            pcm_da: 127,
            pcm_out: 127,
            pcm_next: 127,
            pcm_at: 0,
            pcm_ctrl: 0,
            pcm_ref: 0,
            pcm_hold: 127,
            onebit: false,
            dac_area: 0,
            dac_t: 0,
            dac_from: 0,
            bit_x: 0,
            bit_y: 0,
            next_fp: 0,
            out_l: [0; FRAME_MAX],
            out_r: [0; FRAME_MAX],
            mus_l: [0; FRAME_MAX],
            mus_r: [0; FRAME_MAX],
            n: 0,
            pcm_lines: msx_audio::lines::Lines::new(),
            adpcm_lines: msx_audio::lines::Lines::new(),
        };
        c.ssg[0].reset(Cycles::ZERO);
        c.ssg[1].reset(Cycles::ZERO);
        c.scc_stereo();
        c
    }

    fn scc_stereo(&mut self) {
        self.scc.st = true;
        self.scc.gain = Some(core::array::from_fn(|i| {
            let (l, r) = pan_gain(self.scc_pan[i]);
            (l * 100 / 256, r * 100 / 256)
        }));
    }

    /// 내장판에서 A1h 쓰기가 SSG2·게인·팬(10h 이상)의 것이라 본체 PSG 가 받으면 안 되는가
    pub(crate) fn psg_high(&self) -> bool {
        self.builtin && self.en2 & 2 != 0 && self.io_sel & 0x3F >= 0x10
    }

    /// MMIO 창(7FF0h~7FFFh)의 I/O Enabler2 (7FFFh 읽기)
    pub fn enabler2(&self) -> u8 {
        self.en2
    }

    /// D/A 값 → 나가는 크기 (127 − 값). 본체 PCM 과 같은 눈금(한 칸 = 55)
    fn pcm_level(&self) -> i32 {
        (127 - i32::from(self.pcm_out)) * 55
    }

    /// PCM 넓이를 `t` 까지 쌓음 (BUFF = 1 로 기다리던 값은 15.7 kHz 때에 바뀜). PCM 값을 바꾸기 전에 부른다
    fn dac_to(&mut self, t: u64) {
        if self.pcm_at != 0 && self.pcm_at <= t {
            let at = self.pcm_at.max(self.dac_t);
            self.dac_area += i64::from(self.pcm_level()) * (at - self.dac_t) as i64;
            self.dac_t = at;
            self.pcm_out = self.pcm_next;
            self.pcm_at = 0;
        }
        if t > self.dac_t {
            self.dac_area += i64::from(self.pcm_level()) * (t - self.dac_t) as i64;
            self.dac_t = t;
        }
    }

    /// 표본 시각 `t` 까지의 PCM 평균
    fn dac_sample(&mut self, t: u64) -> i32 {
        self.dac_to(t);
        let span = self.dac_t.saturating_sub(self.dac_from);
        let v = if span == 0 { self.pcm_level() } else { (self.dac_area / span as i64) as i32 };
        self.dac_area = 0;
        self.dac_from = self.dac_t;
        v
    }

    /// 타이머를 지금 시각까지
    fn timer_sync(&mut self, now: u64) {
        let add0 = now.saturating_sub(self.tm_t) * 12;
        self.tm_t = now;
        for i in 0..4 {
            if !self.tm_run[i] || add0 == 0 {
                continue;
            }
            let shift = 10 + 2 * u32::from((self.tm_mode[i] >> 4) & 7);
            let count = u64::from(self.tm_count[i]);
            let mut add = add0;
            loop {
                // 다음에 시간이 차는 곳: (칸 수) >= 값 인 칸의 마지막 클록
                let k = (count + 1).max((self.tm_cnt[i] >> shift) + 1);
                let end = k << shift;
                if self.tm_cnt[i] + add < end {
                    self.tm_cnt[i] += add;
                    break;
                }
                add -= end - self.tm_cnt[i];
                self.tm_flag[i] = true;
                if self.tm_mode[i] & 1 == 0 {
                    self.tm_run[i] = false;
                    self.tm_cnt[i] = end - 1;
                    break;
                }
                self.tm_cnt[i] = 0;
                // 여러 번 돌았으면 한꺼번에 덜어 냄
                add %= (count + 1) << shift;
            }
        }
    }

    fn timer_counter(&self, i: usize) -> u8 {
        let shift = 10 + 2 * u32::from((self.tm_mode[i] >> 4) & 7);
        (self.tm_cnt[i] >> shift) as u8
    }

    fn timer_irq(&self) -> bool {
        (0..4).any(|i| self.tm_flag[i] && self.tm_mode[i] & 0x80 != 0)
    }

    fn pcm_write(&mut self, now: u64, port: u8, v: u8) {
        if port == 0 {
            self.pcm_da = v;
            if self.pcm_ctrl & 1 == 0 {
                self.pcm_out = v;
                self.pcm_at = 0;
            } else {
                self.pcm_next = v;
                self.pcm_at = (now / PCM_TICK + 1) * PCM_TICK;
            }
            if self.pcm_ctrl & 0x08 == 0 {
                self.pcm_ref = now; // 재생 중(SEL = 0) A4h 를 쓰면 카운터 0
            }
        } else {
            if v & 0x10 != 0 && self.pcm_ctrl & 0x10 == 0 {
                self.pcm_hold = self.sample_live();
            }
            if v & 1 == 0 {
                self.pcm_out = self.pcm_da;
                self.pcm_at = 0;
            }
            self.pcm_ctrl = v & 0x1F;
        }
    }

    fn sample_live(&self) -> u8 {
        if self.pcm_ctrl & 0x08 != 0 { 127 } else { self.pcm_out } // SEL = 1: 바깥 입력 없음(무음)
    }

    /// A4h·7FE0h 읽기 = 15.7 kHz 카운터, A5h·7FE1h = 상태 (bit7 = COMP)
    fn pcm_read(&self, now: u64, port: u8) -> u8 {
        if port == 0 {
            ((now.saturating_sub(self.pcm_ref) / PCM_TICK) & 3) as u8
        } else {
            let hold = if self.pcm_ctrl & 0x10 != 0 { self.pcm_hold } else { self.sample_live() };
            (u8::from(self.pcm_out <= hold) << 7) | self.pcm_ctrl
        }
    }

    /// 상태를 불러온 뒤: 저장하지 않는 값(음색 뱅크·SCC 좌우)을 다시 넣음
    fn fixup(&mut self) {
        for ch in 0..9 {
            self.opll.set_bank(ch, self.opll_bank[ch]);
        }
        self.scc_stereo();
        self.n = 0;
    }
}

impl Default for Y8960Core {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for Y8960Core {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "Y8960 en={:02X}/{:02X} vol={:?}", self.en1, self.en2, self.vol)
    }
}

/// Y8960 한 장: 칩 바깥([`Y8960Core`]) + OPL2/ADPCM 칩(512 KiB 라 따로 빌림). 메모리는 껍데기가 잡아 [`crate::msx::enable_y8960`] 로 끼운다
#[derive(Debug)]
pub struct Y8960<'a> {
    pub core: &'a mut Y8960Core,
    pub opl: &'a mut Opl,
}

impl Y8960<'_> {
    /// 리셋 (전원·MSX 리셋): I/O 는 모두 꺼지고 음량 최대, 칩 처음 상태. ADPCM 메모리·SRAM 은 그대로
    pub fn reset(&mut self, now: Cycles) {
        let now = now.get();
        let c = &mut *self.core;
        let builtin = c.builtin;
        *c = Y8960Core::new();
        c.builtin = builtin;
        c.opm_t = now;
        c.tm_t = now;
        c.dac_t = now;
        c.dac_from = now;
        c.next_fp = now << 16;
        self.opl.set_y8960(true);
        self.opl.reset();
    }

    /// 전원을 켠 때 (카트리지를 꽂음): [`Y8960::reset`] + ADPCM 메모리 지움
    pub fn power_on(&mut self, now: Cycles) {
        self.reset(now);
        self.opl.adpcm_ram_mut().fill(0);
    }

    /// `now` 까지 48 kHz 소리를 만든다
    pub fn render(&mut self, now: Cycles) {
        let now = now.get();
        let c = &mut *self.core;
        c.opm.advance(now.saturating_sub(c.opm_t) as u32);
        c.opm_t = now;
        while (c.next_fp >> 16) <= now {
            let t = c.next_fp >> 16;
            c.next_fp += T_PER_SAMPLE_FP;
            let (mut l, mut r) = (0i32, 0i32);
            let (mut ml, mut mr) = (0i32, 0i32);
            // SSG: 음량 레지스터가 모두 0 이면 쉼
            c.ssg_frac += CLOCK;
            let ticks = c.ssg_frac / (16 * RATE);
            c.ssg_frac %= 16 * RATE;
            let vol = |v: u8| i32::from(v);
            for (k, p) in c.ssg.iter_mut().enumerate() {
                if p.reg[8] | p.reg[9] | p.reg[10] == 0 {
                    continue;
                }
                let lv = p.split_sample(ticks.max(1));
                for (ch, &x) in lv.iter().enumerate() {
                    let i = k * 3 + ch;
                    let x = x * vol(c.ssg_gain[i]) / 128 * 1196 / 1000 * vol(c.vol[V_SSG]) / 128;
                    let x = p.lines.gain(ch, x);
                    if p.lines.watching() {
                        p.lines.tap(ch, x * 2);
                    }
                    let (gl, gr) = pan_gain(c.ssg_pan[i]);
                    l += (x * gl) >> 8;
                    r += (x * gr) >> 8;
                }
            }
            // OPLL-EX
            if c.opll_s.quiet < QUIET {
                let (opll, pan) = (&mut c.opll, &c.opll_pan);
                let (xl, xr) = c.opll_s.step(CLOCK / 72, || {
                    let _ = opll.calc();
                    let (mut sl, mut sr) = (0i32, 0i32);
                    for (i, &x) in opll.ch_out().iter().enumerate() {
                        // 리듬(9~13): BD = 7번, HH·SD = 8번, TOM·TC = 9번 채널의 좌우
                        let ch = match i {
                            0..=8 => i,
                            9 => 6,
                            10 | 11 => 7,
                            _ => 8,
                        };
                        let (gl, gr) = pan_gain(pan[ch]);
                        let x = opll.lines.gain(i, i32::from(x));
                        sl += (x * gl) >> 8;
                        sr += (x * gr) >> 8;
                    }
                    (sl, sr)
                });
                // 줄을 꺼서 조용한 것은 "쉼" 으로 보지 않음 (칩은 계속 돌아야 다시 켰을 때 이어짐)
                if c.opll.lines.cut() && c.opll.ch_out().iter().any(|&v| v != 0) {
                    c.opll_s.quiet = 0;
                }
                let xl = xl * 548 / 200 * vol(c.vol[V_OPLL]) / 128;
                let xr = xr * 548 / 200 * vol(c.vol[V_OPLL]) / 128;
                if c.builtin {
                    (ml, mr) = (xl, xr);
                } else {
                    l += xl;
                    r += xr;
                }
            }
            // OPL2 + ADPCM: 타이머·ADPCM 이 표본 수로 가므로 도는 동안은 소리가 없어도 계산
            if c.opl_s.quiet < QUIET || self.opl.timer_running() || self.opl.adpcm_playing() {
                let (opl, pan, adpcm) = (&mut *self.opl, &c.opl_pan, &mut c.adpcm_lines);
                let (xl, xr) = c.opl_s.step(CLOCK / 72, || {
                    let _ = opl.calc();
                    let (mut sl, mut sr) = (0i32, 0i32);
                    for (i, &x) in opl.ch_out().iter().enumerate() {
                        let ch = match i {
                            0..=8 => i,
                            9 => 6,
                            10 | 11 => 7,
                            12 | 13 => 8,
                            _ => 9, // ADPCM
                        };
                        let (gl, gr) = pan_gain(pan[ch]);
                        let x = if i == 14 {
                            let x = adpcm.gain(0, i32::from(x));
                            if adpcm.watching() {
                                adpcm.tap(0, x * 6);
                            }
                            x
                        } else {
                            opl.lines.gain(i, i32::from(x))
                        };
                        sl += (x * gl) >> 8;
                        sr += (x * gr) >> 8;
                    }
                    (sl, sr)
                });
                if (self.opl.lines.cut() || c.adpcm_lines.cut()) && self.opl.ch_out().iter().any(|&v| v != 0) {
                    c.opl_s.quiet = 0;
                }
                l += xl * 272 / 100 * vol(c.vol[V_OPL]) / 128;
                r += xr * 272 / 100 * vol(c.vol[V_OPL]) / 128;
            } else {
                c.opl_s.stop();
            }
            // OPM
            if c.opm_s.quiet < QUIET || c.opm.active() {
                let opm = &mut c.opm;
                let (xl, xr) = c.opm_s.step(CLOCK / 64, || opm.calc());
                l += xl * 68 / 100 * vol(c.vol[V_OPM]) / 128;
                r += xr * 68 / 100 * vol(c.vol[V_OPM]) / 128;
            }
            // PCM (상자 거르기) + 1비트 (직류 빼기)
            // turbo R PCM 의 MUTE(A5h 비트 1 = 0)는 PCM 에만 건다. 회로(88f29ad)는 카트리지 전체를 끄지만,
            // BASIC 확장 롬이 MUTE 를 풀지 않아 OPL2·SCC·OPM 이 안 난다 — 블루MSX 판처럼 함 (마스터님 2026-12-25 "바꿔줘")
            let pcm = c.dac_sample(t);
            let pcm = if c.pcm_ctrl & 2 != 0 { pcm } else { 0 };
            let pcm = c.pcm_lines.gain(0, pcm);
            if c.pcm_lines.watching() {
                c.pcm_lines.tap(0, pcm * 2);
            }
            let x = if c.onebit { CLICK } else { 0 };
            c.bit_y = x - c.bit_x + c.bit_y * 255 / 256;
            c.bit_x = x;
            let d = pcm + c.bit_y;
            l += d;
            r += d;
            let m = vol(c.vol[V_MASTER]); // 마스터 음량
            if c.n < FRAME_MAX {
                c.out_l[c.n] = l * m / 128;
                c.out_r[c.n] = r * m / 128;
                c.mus_l[c.n] = ml * m / 128;
                c.mus_r[c.n] = mr * m / 128;
                c.n += 1;
            }
        }
        c.dac_to(now); // 마지막 표본 뒤 남은 시간 (다음 PCM 쓰기가 값을 바꾸기 전에)
    }

    /// SCC 소리를 프레임 표본에 더하고 마무리 (프레임 끝에 [`Y8960::render`] 뒤 한 번). 표본 수를 돌려줌
    pub fn frame_end(&mut self) -> usize {
        let c = &mut *self.core;
        let n = c.n;
        if (c.scc_live || c.scc.enable != 0) && n > 0 {
            let (mut m, mut tl, mut tr) = ([0i16; FRAME_MAX], [0i16; FRAME_MAX], [0i16; FRAME_MAX]);
            c.scc.mix_st(&mut m, &mut tl, &mut tr, n, 100);
            let v = i32::from(c.vol[V_SCC]) * i32::from(c.vol[V_MASTER]) / 128;
            for i in 0..n {
                c.out_l[i] += i32::from(tl[i]) * v / 128;
                c.out_r[i] += i32::from(tr[i]) * v / 128;
            }
        }
        c.scc_live = false;
        n
    }

    /// 새 프레임: 만든 표본을 비움
    pub fn frame_start(&mut self) {
        self.core.n = 0;
    }

    /// 인터럽트 선 (/INT): MSX-TIMER · OPL2 타이머·ADPCM · OPM 타이머
    pub fn irq(&self) -> bool {
        self.core.timer_irq() || self.opl.status() & 0x80 != 0 || self.core.opm.irq()
    }

    /// 줄마다: 타이머가 돌고 있으면 지금까지 흘림
    pub fn line(&mut self, now: Cycles) {
        self.core.timer_sync(now.get());
        if self.opl.timer_running() || self.opl.adpcm_playing() {
            self.render(now);
        } else {
            let c = &mut *self.core;
            c.opm.advance(now.get().saturating_sub(c.opm_t) as u32);
            c.opm_t = now.get();
        }
    }

    // ---- 레지스터

    fn ssg_write(&mut self, v: u8) {
        self.ssg_write_reg(self.core.ssg_sel & 0x3F, v);
    }

    fn ssg_write_reg(&mut self, r: u8, v: u8) {
        let c = &mut *self.core;
        match r {
            0x00..=0x1F => c.ssg[usize::from(r >> 4)].write(r & 15, v),
            0x20..=0x22 => c.ssg_gain[usize::from(r - 0x20)] = v.min(128),
            0x24..=0x26 => c.ssg_gain[usize::from(r - 0x24) + 3] = v.min(128),
            0x28..=0x2A => c.ssg_pan[usize::from(r - 0x28)] = v,
            0x2C..=0x2E => c.ssg_pan[usize::from(r - 0x2C) + 3] = v,
            _ => {}
        }
    }

    /// A2h 읽기: SSG2 쪽 레지스터만 대답 (SSG1 은 본체 PSG 와 부딪히지 않게 안 함)
    fn ssg_read(&self) -> Option<u8> {
        let c = &*self.core;
        let r = if c.builtin { c.io_sel } else { c.ssg_sel } & 0x3F;
        Some(match r {
            0x1E => 0, // SSG2 포트 A = 카트리지 DIP 스위치 (모두 꺼짐)
            0x10..=0x1F => c.ssg[1].reg[usize::from(r & 15)],
            0x24..=0x26 => c.ssg_gain[usize::from(r - 0x24) + 3],
            0x2C..=0x2E => c.ssg_pan[usize::from(r - 0x2C) + 3],
            _ => return None,
        })
    }

    fn opll_write(&mut self, v: u8) {
        let c = &mut *self.core;
        let r = c.opll_adr;
        match r {
            0x40..=0x48 => {
                let ch = usize::from(r - 0x40);
                c.opll_bank[ch] = v & 3;
                c.opll.set_bank(ch, v & 3);
            }
            0x50..=0x58 => c.opll_pan[usize::from(r - 0x50)] = v,
            0..=0x3F => c.opll.write_reg(u32::from(r), v),
            _ => return,
        }
        c.opll_s.quiet = 0;
    }

    fn opl_address(&mut self, v: u8) {
        self.core.opl_adr = v;
        self.opl.write_io(0, v); // 0Fh 읽기(`read_data`)가 보는 번호
    }

    fn opl_write(&mut self, v: u8) {
        let c = &mut *self.core;
        match c.opl_adr {
            r @ 0xF6..=0xFF => c.opl_pan[usize::from(r - 0xF6)] = v,
            r => self.opl.write_reg(u32::from(r), v),
        }
        c.opl_s.quiet = 0;
    }

    fn opm_write(&mut self, v: u8) {
        let c = &mut *self.core;
        c.opm.write(0, c.opm_adr);
        c.opm.write(1, v);
        c.opm_s.quiet = 0;
    }

    /// I/O 쓰기를 엿봄 (본체 장치에도 그대로 감). 이 카트리지의 것이었으면 `true` (IRQ 선을 다시 볼 것)
    pub fn io_write(&mut self, now: Cycles, p: u8, v: u8) -> bool {
        let (en1, en2) = (self.core.en1, self.core.en2);
        let opl_base = if en2 & 0x10 != 0 { 0xC2 } else { 0xC0 };
        let builtin = self.core.builtin;
        if builtin && p == 0xA0 {
            self.core.io_sel = v; // SSG I/O 가 꺼져 있어도 따라 적음 (나중에 켰을 때 낡은 번호가 남지 않게)
        }
        let mine = match p {
            0x40..=0x42 => true,
            0xAA | 0xAB => true,
            0xA4 | 0xA5 => !builtin, // 내장판: 본체 turbo R PCM 이 있음
            // 내장판: OPLL-EX 가 본체 MSX-MUSIC 대신 (FM-PAC 이 꽂혀 있으면 그 칩이 받으므로 Enabler 를 켠 때만)
            0x7C | 0x7D => en1 & 1 != 0 || builtin && !self.core.fmpac,
            0x7E | 0x7F => en2 & 4 != 0,
            0xA0 | 0xA1 => en2 & 2 != 0,
            0xB0..=0xB3 => en2 & 0x80 != 0,
            _ => en2 & 1 != 0 && p & 0xFE == opl_base,
        };
        if !mine {
            return false;
        }
        self.core.timer_sync(now.get());
        match p {
            0x40 => {
                let c = &mut *self.core;
                c.sys_on = v == 0x80;
                if !c.sys_on {
                    c.sys_sel = false;
                    c.sys_func = false;
                }
            }
            0x41 => {
                let c = &mut *self.core;
                c.sys_sel = c.sys_on && v == 0x02;
                if !c.sys_sel {
                    c.sys_func = false;
                }
            }
            0x42 => {
                let c = &mut *self.core;
                c.sys_func = c.sys_sel && v == 0x01;
            }
            0x7C => self.core.opll_adr = v,
            0x7E => self.core.opm_adr = v,
            0xA0 => self.core.ssg_sel = v,
            0xB0..=0xB3 => self.timer_write(p & 3, v),
            _ => {
                self.render(now);
                match p {
                    0xA4 | 0xA5 => self.core.pcm_write(now.get(), p & 1, v),
                    0xAA => self.core.onebit = v & 0x80 != 0,
                    0xAB => {
                        if v & 0x80 != 0 {
                            self.core.onebit = false; // 모드 설정은 포트 C 를 0 으로
                        } else if (v >> 1) & 7 == 7 {
                            self.core.onebit = v & 1 != 0;
                        }
                    }
                    0x7D => self.opll_write(v),
                    0x7F => self.opm_write(v),
                    // 내장판: 번호는 A0h 로 정한 것 하나, SSG1 (00h~0Fh) 은 본체 PSG 의 것
                    0xA1 if builtin => {
                        let r = self.core.io_sel & 0x3F;
                        if r >= 0x10 {
                            self.ssg_write_reg(r, v);
                        }
                    }
                    0xA1 => self.ssg_write(v),
                    _ if p & 1 == 0 => self.opl_address(v),
                    _ => self.opl_write(v),
                }
            }
        }
        true
    }

    fn timer_write(&mut self, port: u8, v: u8) {
        let c = &mut *self.core;
        let (i, r) = (usize::from((c.tm_index >> 2) & 3), c.tm_index & 3);
        match port {
            0 => c.tm_index = v,
            1 => match r {
                0 => c.tm_mode[i] = v & 0xF1,
                1 => c.tm_count[i] = v,
                2 => {
                    c.tm_run[i] = v & 1 != 0;
                    if v & 2 != 0 {
                        c.tm_cnt[i] = 0;
                    }
                }
                _ => {}
            },
            2 => {
                for (k, f) in c.tm_flag.iter_mut().enumerate() {
                    if v & (1 << k) != 0 {
                        *f = false;
                    }
                }
            }
            _ => c.tm_sel = if v < 4 { v } else { 4 },
        }
    }

    fn timer_read(&mut self, port: u8) -> u8 {
        let c = &*self.core;
        match port {
            0 => c.tm_index,
            1 => {
                let i = usize::from((c.tm_index >> 2) & 3);
                match c.tm_index & 3 {
                    0 => c.tm_mode[i],
                    1 => c.tm_count[i],
                    2 => u8::from(c.tm_run[i]),
                    _ => 0,
                }
            }
            2 => (0..4).fold(0, |a, k| a | (u8::from(c.tm_flag[k]) << k)),
            _ => {
                if c.tm_sel < 4 { c.timer_counter(usize::from(c.tm_sel)) } else { 0xFF }
            }
        }
    }

    /// I/O 읽기: 이 카트리지가 대답하면 `Some`
    pub fn io_read(&mut self, now: Cycles, p: u8) -> Option<u8> {
        let en2 = self.core.en2;
        let opl_base = if en2 & 0x10 != 0 { 0xC2 } else { 0xC0 };
        match p {
            0x40 => self.core.sys_on.then_some(0x7F),
            0x41 => self.core.sys_sel.then_some(0xFD),
            0x42 => self.core.sys_sel.then_some(if self.core.sys_func { 0xFE } else { 0xFF }),
            0x7F if en2 & 4 != 0 => {
                self.render(now);
                // BUSY 는 늘 0: 실물은 쓰기 대기줄(16칸)과 /WAIT 로 쓰기를 안 버리므로, 바로 반영해도 결과가 같다
                Some(self.core.opm.status())
            }
            0xA2 if en2 & 2 != 0 => self.ssg_read(),
            0xB0..=0xB3 if en2 & 0x80 != 0 => {
                self.core.timer_sync(now.get());
                Some(self.timer_read(p & 3))
            }
            _ if en2 & 1 != 0 && p & 0xFE == opl_base => {
                self.render(now);
                Some(if p & 1 == 0 { self.opl.status() | 0x06 } else { self.opl.read_data() })
            }
            _ => None,
        }
    }

    /// MMIO 창 쓰기 (`a` = 7FE0h·7FE1h 또는 7FF0h~7FFFh)
    pub fn mmio_write(&mut self, now: Cycles, a: u16, v: u8) {
        self.core.timer_sync(now.get());
        self.render(now);
        let c = &mut *self.core;
        match a {
            0x7FE0 | 0x7FE1 => c.pcm_write(now.get(), (a & 1) as u8, v),
            0x7FF0 => c.ssg_sel = v,
            0x7FF1 => self.ssg_write(v),
            0x7FF2 => self.opl_address(v),
            0x7FF3 => self.opl_write(v),
            0x7FF4 => c.opll_adr = v,
            0x7FF5 => self.opll_write(v),
            0x7FF6 => c.en1 = v & 1,
            0x7FF7 => c.vol[V_SSG] = v.min(128),
            0x7FF8 => c.vol[V_OPLL] = v.min(128),
            0x7FF9 => c.vol[V_OPL] = v.min(128),
            0x7FFA => c.vol[V_SCC] = v.min(128),
            0x7FFB => c.opm_adr = v,
            0x7FFC => self.opm_write(v),
            0x7FFD => c.vol[V_OPM] = v.min(128),
            0x7FFE => c.vol[V_MASTER] = v.min(128),
            0x7FFF => c.en2 = v & 0x97,
            _ => {}
        }
    }

    /// MMIO 읽기 (7FE0h·7FE1h·7FFFh 만 대답, 그 밖은 `None` = 메모리 내용)
    pub fn mmio_read(&mut self, now: Cycles, a: u16) -> Option<u8> {
        match a {
            0x7FE0 | 0x7FE1 => {
                self.render(now);
                Some(self.core.pcm_read(now.get(), (a & 1) as u8))
            }
            0x7FFF => Some(self.core.en2),
            _ => None,
        }
    }

    /// SCC 레지스터 창 쓰기 (`off` = 창 시작 9800h·7800h 부터)
    pub fn scc_write(&mut self, now: Cycles, off: u16, v: u8) {
        self.render(now);
        let c = &mut *self.core;
        c.scc.render(c.n);
        c.scc_live = true;
        match off {
            0x000..=0x09F | 0x0E0..=0x0FF => c.scc.write(off as u8, v),
            0x100..=0x104 => {
                c.scc_pan[usize::from(off - 0x100)] = v;
                c.scc_stereo();
            }
            _ => {}
        }
    }

    /// SCC 레지스터 창 읽기: 파형만 (나머지는 정해지지 않음 = FFh)
    pub fn scc_read(&self, off: u16) -> u8 {
        if off < 0x80 { self.core.scc.read(off as u8) } else { 0xFF }
    }

    /// 상태를 불러온 뒤
    pub(crate) fn fixup(&mut self) {
        self.opl.set_y8960(true);
        self.core.fixup();
    }

    /// 상태 저장 (칩·레지스터. SRAM 은 메모리 덩이에)
    pub(crate) fn st(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        let c = &mut *self.core;
        v.enter("y8960");
        c.ssg[0].st(v, "ssg0");
        c.ssg[1].st(v, "ssg1");
        c.opll.st(v, "opll");
        c.opm.st(v, "opm");
        c.scc.st(v, "scc");
        c.opll_s.st(v, "opll_s");
        c.opl_s.st(v, "opl_s");
        c.opm_s.st(v, "opm_s");
        crate::st_fields!(v, c; en1, en2, vol, sys_on, sys_sel, sys_func, ssg_sel, ssg_gain, ssg_pan, ssg_frac, opll_adr, opll_bank, opll_pan, opl_adr, opl_pan, opm_adr, opm_t, scc_pan);
        crate::st_fields!(v, c; tm_index, tm_sel, tm_mode, tm_count, tm_run, tm_flag, tm_cnt, tm_t);
        crate::st_fields!(v, c; pcm_da, pcm_out, pcm_next, pcm_at, pcm_ctrl, pcm_ref, pcm_hold, onebit, dac_area, dac_t, dac_from, bit_x, bit_y, next_fp);
        self.opl.st(v, "opl");
        if c.builtin {
            crate::st_fields!(v, c; io_sel);
        }
        v.leave();
    }
}


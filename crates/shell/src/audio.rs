// made in Kim.T.W. 수정일 : 2026-12-19
//! 소리 출력 단계 — 9.0.23 `kernel/hda.c` `hda_write2` 의 계산 부분 + `sndrs.h`(속도 맞춤·부드러운 자르기) + `sndlat.c`(목표 지연) (S1c).
//!
//! 프레임마다 MSX 소리(48 kHz 모노 약 800 샘플)를 HDA 링(스테레오 8192 프레임)에 쓴다:
//! 재생 위치와 쓴 자리 사이(지연)를 목표(33 ms)에 맞게 — 모자라면 앞으로 건너뛰고 무음, 목표 지연을 늘림 / 넘치면 나머지 버림·목표를 줄임 /
//! 그 사이의 작은 차이는 선형 보간으로 속도를 ±0.5 % 안에서 천천히 맞춤(음 떨림 없게). 직류 제거, 음량(기본 70 → ×1.4), HDMI 는 ×2, 부드러운 자르기.
//! 하드웨어는 [`AudioOut`] 로만 닿는다(호스트 시험에서는 가짜 장치).

pub const RING_FRAMES: i32 = 8192;
pub const TARGET_LAT: i32 = 1600;
const LOW_LAT: i32 = 400;
const SNDLAT_STEP: i32 = 400;
/// 모자람 없이 이만큼(프레임, 10 초) 지나면 목표 지연을 이만큼(샘플, ≈6.7 ms) 되돌린다 — 부팅 때 파일 읽기로 모자람이 나도 곡 내내 늦지 않게 (2026-12-15, 전엔 20 초에 160)
const SNDLAT_DOWN_FRAMES: i32 = 600;
const SNDLAT_DOWN_STEP: i32 = 320;
const SNDLAT_UP_STEP: i32 = 800;
const SNDLAT_OLD_MAX: i32 = 5000;
const SNDLAT_FRAME_NOMINAL: i32 = 800;
const SNDLAT_SAFETY: i32 = 480;
const SNDLAT_OVER_MARGIN: i32 = 256;
const SNDRS_KNEE: i32 = 23000;
/// 재생 위치 뒤로 이만큼(프레임, ≈5 ms)은 비우지 않는다 — 위치 보고가 실제 재생보다 앞설 수 있음
const CLR_GUARD: i32 = 256;

/// 출력 장치 (HDA)
pub trait AudioOut {
    /// 재생 위치 날값 (바이트)
    fn raw_pos(&self) -> u32;
    /// 스트림이 돌고 FIFO 준비됨 (위치만 멈춘 장치 판별)
    fn running(&self) -> bool;
    /// 다시 열기 (위치가 멈췄을 때)
    fn reopen(&mut self) -> bool;
    /// 디지털(HDMI·DP) 출력 — 2 배
    fn digital(&self) -> bool;
    /// 링 (스테레오 16비트 × RING_FRAMES)
    fn ring(&mut self) -> &mut [i16];
    /// 링 프레임 [first, first+count) 를 장치가 볼 수 있게
    fn flush(&mut self, first: usize, count: usize);
    /// 헤드폰 감지 등 (약 0.5 초마다)
    fn poll(&mut self);
}

/// 링 전체를 무음으로 — 화면 위 메뉴가 열려 기계가 멈춘 동안 장치가 링을 되풀이해 마지막 소리가 계속 나지 않게.
/// (9.0.23 `play_audio` 는 멈춘 동안 프레임마다 무음을 쓴다. R 의 메뉴 고리는 소리를 안 쓰므로 열 때 한 번 비운다 — 들리는 결과는 같음.)
pub fn silence_ring<D: AudioOut>(dev: &mut D) {
    let r = dev.ring();
    r.fill(0);
    let frames = r.len() / 2;
    dev.flush(0, frames);
}

/// 소리 장치를 바꿀 때 앞 장치 링에서 줄여 끄는 길이 (프레임, 48 kHz 에서 10 ms)
pub const SWITCH_FADE: i32 = 480;

/// 앞 장치의 링을 끈다 (실행 중 출력 전환 — `sndsel::Switch::switch_to`): 재생 위치 바로 뒤 [`CLR_GUARD`] 는 그대로 두고(이미 나가는 중일 수 있음),
/// 그다음 [`SWITCH_FADE`] 프레임은 점점 작게, 나머지는 0. 딱 소리 없이 끊기고 지난 바퀴 소리가 되풀이되지 않는다. 기다리지 않는다.
pub fn fade_out_ring<D: AudioOut>(dev: &mut D) {
    let pos = (dev.raw_pos() / 4) as i32;
    let r = dev.ring();
    let frames = (r.len() / 2) as i32;
    if frames == 0 {
        return;
    }
    let start = pos + CLR_GUARD;
    for k in 0..frames - CLR_GUARD.min(frames) {
        let q = ((start + k).rem_euclid(frames) * 2) as usize;
        if k < SWITCH_FADE {
            let g = SWITCH_FADE - k;
            r[q] = (i32::from(r[q]) * g / SWITCH_FADE) as i16;
            r[q + 1] = (i32::from(r[q + 1]) * g / SWITCH_FADE) as i16;
        } else {
            r[q] = 0;
            r[q + 1] = 0;
        }
    }
    dev.flush(0, frames as usize);
}

fn sndlat_max_target(ring: i32) -> i32 {
    (ring - SNDLAT_OVER_MARGIN - SNDLAT_FRAME_NOMINAL - SNDLAT_SAFETY).min(SNDLAT_OLD_MAX)
}
fn sndlat_after_underrun(target: i32, ring: i32) -> i32 {
    let cap = sndlat_max_target(ring);
    if target >= cap {
        return target.min(cap);
    }
    (target + SNDLAT_UP_STEP).min(cap)
}
fn sndlat_after_overflow(target: i32, base: i32) -> i32 {
    (target - SNDLAT_STEP).max(base)
}

/// 출력 직전 부드러운 한계 (23000 까지 그대로, 그 위는 32767 로 점근) — 9.0.23 `sndrs_soft`
pub fn soft(s: i32) -> i32 {
    let a = s.abs();
    if a <= SNDRS_KNEE {
        return s;
    }
    let r = 32767 - SNDRS_KNEE;
    let over = (a - SNDRS_KNEE).min(0x3FFF_FFFF / 2);
    let o = SNDRS_KNEE + (i64::from(r) * i64::from(over) / i64::from(over + r)) as i32;
    if s < 0 { -o } else { o }
}

/// 직류 제거기 한 채널 — 1차 고역 통과 `y = x − 앞x + y·(1 − 2⁻¹²)`, 차단 약 1.9 Hz (48 kHz).
/// 9.0.23 은 `y·255/256`(약 30 Hz)이라 베이스가 깎이고 PSG 로 내는 샘플(목소리·드럼)의 평평한 부분이 5 ms 안에 처졌다.
/// 이것은 20 Hz 에서도 0.05 dB 안쪽, 50 Hz 네모파의 평평한 부분도 10 ms 동안 11 % 만 처진다. 상태는 Q16 이라 정수로 잘라 생기는 오차가 쌓이지 않는다.
#[derive(Clone, Copy, Default)]
pub struct DcBlock {
    x: i32,
    y: i64,
}

impl DcBlock {
    const SHIFT: u32 = 12;

    pub fn step(&mut self, x: i32) -> i32 {
        self.y += (i64::from(x) - i64::from(self.x)) << 16;
        self.y -= self.y >> Self::SHIFT;
        self.x = x;
        ((self.y + (1 << 15)) >> 16) as i32
    }
}

/// 속도 맞춤 상태 (9.0.23 `SndRs`)
#[derive(Clone, Copy)]
struct Rs {
    p: u32,
    prev_l: i32,
    prev_r: i32,
    d_avg: i32,
    init: bool,
}

impl Rs {
    fn new(target: i32) -> Self {
        Self {
            p: 0,
            prev_l: 0,
            prev_r: 0,
            d_avg: target,
            init: false,
        }
    }
    /// 9.0.23 `sndrs_step` (기본 루틴): 지연 평균이 목표보다 많으면 빨리 먹음, ±0.5 %
    fn step(&mut self, d: i32, target: i32) -> i32 {
        self.d_avg += (d - self.d_avg) / 16;
        let err = self.d_avg - target;
        let adj = ((i64::from(err) * 65536 / (48000 * 4)) as i32).clamp(-327, 327);
        65536 + adj
    }
    /// 9.0.23 `sndrs_run`: 왼쪽 `l`·오른쪽 `r`(길이 같음, 모노면 같은 조각)를 같은 `step` 걸음으로 읽어 `out_l`·`out_r` 에. 쓴 개수.
    fn run<T: Copy + Into<i32>>(
        &mut self,
        l: &[T],
        r: &[T],
        step: i32,
        out_l: &mut [i32],
        out_r: &mut [i32],
    ) -> usize {
        let n = l.len().min(r.len());
        if !self.init {
            self.init = true;
            self.prev_l = if n > 0 { l[0].into() } else { 0 };
            self.prev_r = if n > 0 { r[0].into() } else { 0 };
        }
        let mut o = 0;
        let cap = out_l.len().min(out_r.len());
        while o < cap {
            let i = (self.p >> 16) as usize;
            let f = i64::from(self.p & 0xFFFF);
            if i >= n {
                break;
            }
            let (al, ar) = if i > 0 {
                (l[i - 1].into(), r[i - 1].into())
            } else {
                (self.prev_l, self.prev_r)
            };
            let (bl, br): (i32, i32) = (l[i].into(), r[i].into());
            out_l[o] = al + ((i64::from(bl - al) * f) >> 16) as i32;
            out_r[o] = ar + ((i64::from(br - ar) * f) >> 16) as i32;
            o += 1;
            self.p = self.p.wrapping_add(step as u32);
        }
        if (self.p >> 16) as usize >= n {
            self.p = self.p.wrapping_sub((n as u32) << 16);
            if n > 0 {
                self.prev_l = l[n - 1].into();
                self.prev_r = r[n - 1].into();
            }
        }
        o
    }
}

/// 소리 묶음 — 메인 고리의 믹서·출력 쓰기 상태·MIDI 출력·MIDI 통계를 한곳에 (구조조정 P4 단계 5-2).
/// 옛 `main_loop` 지역 변수 `mixer`·`snd`·`midi_out`·`midi_sent`·`midi_usb`·`midi_got` 를 이름 그대로 필드로 옮겼다.
pub struct Audio {
    /// 채널별 음량·음소거 (INI 값에서 시작)
    pub mixer: crate::settings::Mixer,
    /// 출력 링 쓰기 상태
    pub snd: Writer,
    /// MIDI 출력(내장 합성·USB MIDI 보내기·SMF 녹음)
    pub midi_out: crate::midicfg::MidiOut,
    /// 프로그램이 MSX-MIDI 로 보낸 바이트 수
    pub midi_sent: u64,
    /// 그중 USB MIDI 로 나간 바이트 수
    pub midi_usb: u64,
    /// USB MIDI 에서 받은 바이트 수
    pub midi_got: u64,
    /// MSX 프로그램이 MIDI 를 마지막으로 보낸 TSC (0 = 아직 안 보냄) — 전면창을 열 때 MSX 를 멈출지·파일 연주를 멈출지 본다
    pub midi_sent_at: u64,
    /// 믹서에서 나간 소리(MSX 음원·MIDI 모두)가 마지막으로 들릴 만큼 컸던 시각 (TSC, 0 = 아직 없음) — 소리가 나는 동안 디스크 가속을 하지 않는 데 씀
    pub loud_at: u64,
    /// 마지막으로 쓸 때의 [`crate::pace::Pace::paused`] — 달라졌으면 일부러 멈췄다 돌아온 것
    pub paused_seen: u64,
    /// 마지막 MSX 프레임의 표본 수 — MSX 가 멈춘 동안 MIDI 만 도는 프레임도 같은 박자로 (`Msx::midi_only_frame`)
    pub last_n: usize,
}

impl Audio {
    /// 쓰기 상태 `snd` 와 믹서·MIDI 출력으로 묶는다. MIDI 통계는 0 에서 시작.
    pub fn new(
        mixer: crate::settings::Mixer,
        snd: Writer,
        midi_out: crate::midicfg::MidiOut,
    ) -> Self {
        Self {
            mixer,
            snd,
            midi_out,
            midi_sent: 0,
            midi_usb: 0,
            midi_got: 0,
            midi_sent_at: 0,
            loud_at: 0,
            paused_seen: 0,
            last_n: 0,
        }
    }
}

/// 링 쓰기 상태 (9.0.23 `hda.c` 의 전역 상태들)
pub struct Writer {
    wpos: i32,
    tgt_lat: i32,
    ok_frames: i32,
    prev_pos: i32,
    prev_q: i32,
    rs: Rs,
    /// 직류 제거 (왼쪽·오른쪽)
    dc: [DcBlock; 2],
    /// 노트북 스피커 보정 세기 0 끔 (부르는 쪽이 내장 스피커일 때만 켬) 과 그 필터 상태
    pub speaker_fix: u8,
    fx: crate::spkfx::SpkFx,
    stall_frames: i32,
    last_raw: i64,
    recoveries: i32,
    est_pos: i32,
    /// 첫 쓰기에서 쓸 자리를 그때의 재생 위치에 맞춘다 (장치가 먼저 돌고 있던 USB 오디오·virtio-snd 용 — HDA 는 9.0.23 과 같게 켜지 않음)
    center_first: bool,
    /// [`Writer::gate`] 가 소리를 끊어 둔 중
    gated: bool,
    /// 링에서 "이미 재생이 지나가 0 으로 비운" 구간의 끝 (다음에 비울 첫 프레임, −1 = 아직 모름)
    clr: i32,
    /// 위치를 추정으로 (장치가 위치를 안 알려 줌)
    pub estimated: bool,
    /// 모자람(건너뜀)·넘침(버림)·자르기 횟수 — 소리 끊김 계수 (S1d)
    pub under: u32,
    pub over: u32,
    pub clip: u32,
    pub peak: i32,
    /// 링에 쓴 소리의 가장 큰 크기 (시험판 10 초 줄이 읽고 0 으로) · 들어온 소리(믹서 전, 넓은 값)의 가장 큰 크기 · 곱한 크기(마스터, 끔이면 0)
    pub peak_win: i32,
    pub in_peak_win: i32,
    pub gain_last: i32,
    /// 쓴 횟수(프레임), 처음 8 번 모자람이 난 쓰기 번호 — 끊김이 언제 나는지
    pub writes: u32,
    pub under_at: [u32; 8],
    /// 장치가 가져간(재생 위치가 나아간) 프레임 합 — 장치 재생 속도 재기
    pub consumed: u64,
    /// 진단(시험판 10 초 줄): 쓰기 때마다 링에 쌓여 있던 양(프레임)의 가장 작은·가장 큰 값, 합, 횟수 — [`Writer::lat_take`]
    lat_min: i32,
    lat_max: i32,
    lat_sum: i64,
    lat_n: u32,
    last_q: i32,
    /// 장치를 바꾼 뒤 남은 키워 올리기 프레임 ([`Writer::switched`], 0 = 끝)
    fade_in: i32,
}

impl Writer {
    /// `estimated` = 장치가 처음부터 위치를 안 알려 줌
    pub fn new(estimated: bool) -> Self {
        Self {
            wpos: TARGET_LAT,
            tgt_lat: TARGET_LAT,
            ok_frames: 0,
            prev_pos: -1,
            prev_q: 0,
            rs: Rs::new(TARGET_LAT),
            dc: [DcBlock::default(); 2],
            speaker_fix: 0,
            fx: crate::spkfx::SpkFx::default(),
            stall_frames: 0,
            last_raw: -1,
            recoveries: 0,
            est_pos: 0,
            center_first: false,
            gated: false,
            clr: -1,
            estimated,
            under: 0,
            over: 0,
            clip: 0,
            peak: 0,
            peak_win: 0,
            in_peak_win: 0,
            gain_last: 0,
            writes: 0,
            under_at: [0; 8],
            consumed: 0,
            lat_min: i32::MAX,
            lat_max: 0,
            lat_sum: 0,
            lat_n: 0,
            last_q: 0,
            fade_in: 0,
        }
    }

    /// 소리 장치를 바꾼 뒤(실행 중 HDA ↔ USB) 부른다: 새 장치의 재생 위치에 자리를 새로 맞추고(다음 쓰기에서 위치 + 목표 지연),
    /// 위치 멈춤·다시 열기 기록을 지우고, 첫 [`SWITCH_FADE`] 프레임은 0 에서 키워 올린다(딱 소리 없이). 모자람으로 세지 않는다.
    /// `estimated` = 새 장치가 위치를 안 알려 줌(HDA 의 `pos_estimated`). 스피커 보정 필터 상태도 새로.
    pub fn switched(&mut self, estimated: bool) {
        self.estimated = estimated;
        self.est_pos = 0;
        self.wpos = TARGET_LAT;
        self.tgt_lat = TARGET_LAT;
        self.ok_frames = 0;
        self.rs = Rs::new(TARGET_LAT);
        self.fx = crate::spkfx::SpkFx::default();
        self.stall_frames = 0;
        self.recoveries = 0;
        self.clr = -1;
        self.prev_pos = -1;
        self.prev_q = 0;
        self.last_raw = -1;
        self.center_first = true;
        self.fade_in = SWITCH_FADE;
    }

    /// 지난번 뒤 쓰기 때마다 링에 쌓여 있던 양 (가장 작은, 가장 큰, 평균: 프레임 = 48 kHz 에서 샘플, 쓴 횟수)을 돌려주고 지운다 — 소리가 얼마나 늦게 나가는지 (시험판 로그)
    pub fn lat_take(&mut self) -> (i32, i32, i32, u32) {
        let n = self.lat_n;
        let r = if n == 0 { (0, 0, 0, 0) } else { (self.lat_min, self.lat_max, (self.lat_sum / i64::from(n)) as i32, n) };
        self.lat_min = i32::MAX;
        self.lat_max = 0;
        self.lat_sum = 0;
        self.lat_n = 0;
        r
    }

    /// 첫 쓰기에서 쓸 자리를 그때의 재생 위치 + 목표 지연에 맞추게 한다. 장치가 쓰기 전부터 돌고 있어 첫 위치가 0 이 아닌 백엔드(USB 오디오·virtio-snd)가 쓴다 —
    /// 안 맞추면 처음 몇 초 동안 "넘침"으로 소리를 버리며 천천히 맞춰진다. 첫 위치가 0 이면 결과가 같다(HDA 는 9.0.23 과 같게 쓰지 않음).
    pub fn center_on_first_write(&mut self) {
        self.center_first = true;
    }

    /// **일부러** 멈췄다 돌아온 뒤(파일 읽기·쓰기 등, 링을 비우고 멈춤) 부른다: 다음 쓰기에서 지금 재생 위치 + 목표 지연으로 자리만 다시 맞춘다.
    /// 부르지 않으면 모자람으로 세어 목표 지연이 늘고(한 번에 +16.7 ms), 원래대로 돌아오는 데 100 초쯤 걸린다.
    pub fn after_pause(&mut self) {
        self.center_first = true;
        self.prev_pos = -1;
        self.last_raw = -1;
        self.stall_frames = 0;
        self.rs.d_avg = self.tgt_lat;
    }

    /// 프레임마다 부른다: 이번 프레임의 소리를 낼 것인가(`on`). 최대 속도·디스크 읽기처럼 프레임이 실제보다 빨리 도는 동안에 쓰면
    /// 링에 소리가 쌓여 0.16 초까지 늦어지므로 내지 않는다 (9.0.23 `play_audio`: `fe_speed_pct() == 0` 이면 무음).
    /// 끊을 때 링을 비우고, 다시 낼 때는 모자람으로 세지 않고 자리를 새로 맞춘다. `on` 을 그대로 돌려준다.
    pub fn gate<D: AudioOut>(&mut self, dev: &mut D, on: bool) -> bool {
        if !on {
            if !self.gated {
                silence_ring(dev);
                self.gated = true;
            }
        } else if self.gated {
            self.gated = false;
            self.after_pause();
        }
        on
    }

    /// 이번 쓰기 직전에 링에 쌓여 있던 양 (프레임) — 시험판 끊김 줄용
    pub fn last_queue(&self) -> i32 {
        self.last_q
    }

    /// 목표 지연 (샘플)
    pub fn target(&self) -> i32 {
        self.tgt_lat
    }

    /// 재생 위치가 이미 지나간 칸을 0 으로 비운다 (문서 §0 #2): 메인 고리가 오래 서서 장치가 쓴 자리를 앞질러 가도
    /// 지난 바퀴의 소리가 되풀이되지 않고 무음이 되게 한다. 위치 보고가 FIFO 만큼 앞설 수 있어(AMD 등) 위치 뒤 `CLR_GUARD` 프레임은 남긴다.
    fn clear_behind<D: AudioOut>(&mut self, dev: &mut D, pos: i32) {
        let target = (pos - CLR_GUARD).rem_euclid(RING_FRAMES);
        if self.clr < 0 {
            self.clr = target;
            return;
        }
        let n = (target - self.clr).rem_euclid(RING_FRAMES);
        if n == 0 {
            return;
        }
        if n > RING_FRAMES / 2 {
            self.clr = target; // 위치가 거꾸로 간 것(다시 열기 등) — 비우지 않고 기준만 맞춤
            return;
        }
        let ring = dev.ring();
        for k in 0..n {
            let q = ((self.clr + k) % RING_FRAMES) as usize;
            ring[q * 2] = 0;
            ring[q * 2 + 1] = 0;
        }
        let first = self.clr;
        if first + n <= RING_FRAMES {
            dev.flush(first as usize, n as usize);
        } else {
            dev.flush(first as usize, (RING_FRAMES - first) as usize);
            dev.flush(0, (first + n - RING_FRAMES) as usize);
        }
        self.clr = target;
    }

    /// 한 프레임 소리 쓰기 (9.0.23 `hda_write2`, 모노). `volume` 0~100 (출력 = 입력 × volume / 50), `mute`.
    pub fn write<D: AudioOut, T: Copy + Into<i32>>(&mut self, dev: &mut D, mono: &[T], volume: i32, mute: bool) {
        self.write_stereo(dev, mono, mono, volume, mute);
    }

    /// 한 프레임 소리 쓰기, 좌우 따로 (`left`·`right` 길이 같음). 나머지는 [`Writer::write`] 와 같다.
    /// 16비트로 자르기 전의 넓은 값(`i32`)을 받으면 직류를 먼저 빼고 나서 부드럽게 자른다 (PSG 처럼 한쪽으로 치우친 소리가 자르기에 먼저 걸리지 않게).
    pub fn write_stereo<D: AudioOut, T: Copy + Into<i32>>(
        &mut self,
        dev: &mut D,
        left: &[T],
        right: &[T],
        volume: i32,
        mute: bool,
    ) {
        let n = left.len().min(right.len());
        let (left, right) = (&left[..n], &right[..n]);
        for (&a, &b) in left.iter().zip(right) {
            let (a, b): (i32, i32) = (a.into(), b.into());
            self.in_peak_win = self.in_peak_win.max(a.saturating_abs()).max(b.saturating_abs());
        }
        self.writes = self.writes.wrapping_add(1);
        dev.poll();
        let raw = dev.raw_pos();
        let pos;
        if self.estimated {
            pos = self.est_pos;
            self.est_pos = (self.est_pos + n as i32) % RING_FRAMES;
        } else {
            if i64::from(raw) == self.last_raw {
                self.stall_frames += 1;
                if self.stall_frames > 120 {
                    // 약 2 초 재생 위치 멈춤
                    self.stall_frames = 0;
                    if dev.running() {
                        self.estimated = true;
                        self.est_pos = (self.wpos - TARGET_LAT + RING_FRAMES) % RING_FRAMES;
                        return;
                    }
                    if self.recoveries < 3 {
                        self.last_raw = -1;
                        self.recoveries += 1;
                        if dev.reopen() {
                            self.clr = -1;
                            self.wpos = TARGET_LAT;
                            self.prev_pos = -1;
                            self.rs = Rs::new(TARGET_LAT);
                            self.tgt_lat = TARGET_LAT;
                            self.ok_frames = 0;
                        }
                        return;
                    }
                    self.estimated = true;
                    self.est_pos = (self.wpos - TARGET_LAT + RING_FRAMES) % RING_FRAMES;
                }
            } else {
                self.stall_frames = 0;
                self.last_raw = i64::from(raw);
            }
            pos = (raw / 4) as i32 % RING_FRAMES;
        }
        if self.prev_pos >= 0 {
            self.consumed += ((pos - self.prev_pos + RING_FRAMES) % RING_FRAMES) as u64;
        }
        if self.center_first {
            self.center_first = false;
            if self.prev_pos < 0 && !self.estimated {
                self.wpos = (pos + self.tgt_lat) % RING_FRAMES;
            }
        }
        self.clear_behind(dev, pos);
        let mut d = (self.wpos - pos + RING_FRAMES) % RING_FRAMES;
        // 쌓아 둔 양보다 오래 멈췄다 돌아오면 넘침이 아니라 모자람
        if !self.estimated
            && self.prev_pos >= 0
            && (pos - self.prev_pos + RING_FRAMES) % RING_FRAMES > self.prev_q
        {
            d = 0;
        }
        self.last_q = d.max(0);
        if d < LOW_LAT {
            // 모자람: 앞으로 건너뛰고 그 자리는 무음
            if (self.under as usize) < self.under_at.len() {
                self.under_at[self.under as usize] = self.writes;
            }
            self.under += 1;
            self.tgt_lat = sndlat_after_underrun(self.tgt_lat, RING_FRAMES);
            self.ok_frames = 0;
            let np = (pos + self.tgt_lat) % RING_FRAMES;
            let ring = dev.ring();
            for k in 0..self.tgt_lat {
                let q = ((pos + k) % RING_FRAMES) as usize;
                ring[q * 2] = 0;
                ring[q * 2 + 1] = 0;
            }
            dev.flush(0, RING_FRAMES as usize);
            self.wpos = np;
            d = self.tgt_lat;
            self.rs.d_avg = self.tgt_lat;
        } else if self.tgt_lat > TARGET_LAT {
            self.ok_frames += 1;
            if self.ok_frames >= SNDLAT_DOWN_FRAMES {
                self.ok_frames = 0;
                self.tgt_lat = (self.tgt_lat - SNDLAT_DOWN_STEP).max(TARGET_LAT);
            }
        }
        let dq = d.max(0);
        self.lat_min = self.lat_min.min(dq);
        self.lat_max = self.lat_max.max(dq);
        self.lat_sum += i64::from(dq);
        self.lat_n += 1;
        let mut gain = if mute { 0 } else { volume };
        if dev.digital() {
            gain *= 2; // HDMI·DP 는 앰프가 없어 소리가 작음
        }
        self.gain_last = gain;
        let fw0 = self.wpos;
        let mut fcnt = 0;
        let (left, right) = (&left[..n.min(2000)], &right[..n.min(2000)]);
        let step = self.rs.step(d, self.tgt_lat);
        let mut rl = [0i32; 2400];
        let mut rr = [0i32; 2400];
        let on = self.rs.run(left, right, step, &mut rl, &mut rr);
        for (&x, &xr) in rl[..on].iter().zip(&rr[..on]) {
            let dd = (self.wpos - pos + RING_FRAMES) % RING_FRAMES;
            if dd > RING_FRAMES - SNDLAT_OVER_MARGIN {
                self.over += 1; // 넘침: 나머지 버림, 목표 한 단계 내림
                self.tgt_lat = sndlat_after_overflow(self.tgt_lat, TARGET_LAT);
                break;
            }
            let (y, yr) = (self.dc[0].step(x), self.dc[1].step(xr)); // 직류 제거
            let (y, yr) = self.fx.step(self.speaker_fix, y, yr);
            let (mut s, mut sr) = (((i64::from(y) * i64::from(gain)) / 50) as i32, ((i64::from(yr) * i64::from(gain)) / 50) as i32);
            if self.fade_in > 0 {
                // 장치를 바꾼 직후: 0 에서 키워 올림
                let k = SWITCH_FADE - self.fade_in;
                (s, sr) = (s * k / SWITCH_FADE, sr * k / SWITCH_FADE);
                self.fade_in -= 1;
            }
            if !(-32768..=32767).contains(&s) || !(-32768..=32767).contains(&sr) {
                self.clip += 1;
            }
            let (s, sr) = (soft(s), soft(sr));
            self.peak = self.peak.max(s.abs()).max(sr.abs());
            self.peak_win = self.peak_win.max(s.abs()).max(sr.abs());
            let ring = dev.ring();
            ring[self.wpos as usize * 2] = s as i16;
            ring[self.wpos as usize * 2 + 1] = sr as i16;
            self.wpos = (self.wpos + 1) % RING_FRAMES;
            fcnt += 1;
        }
        self.prev_pos = pos;
        self.prev_q = (self.wpos - pos + RING_FRAMES) % RING_FRAMES;
        if fcnt > 0 {
            if fw0 + fcnt <= RING_FRAMES {
                dev.flush(fw0 as usize, fcnt as usize);
            } else {
                dev.flush(fw0 as usize, (RING_FRAMES - fw0) as usize);
                dev.flush(0, (fw0 + fcnt - RING_FRAMES) as usize);
            }
        }
    }
}


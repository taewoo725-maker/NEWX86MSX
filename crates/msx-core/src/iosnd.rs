// made in Kim.T.W. 수정일 : 2026-12-29
//! I-O 동작음 (믹서 채널 `Ch::Io`): 플로피 모터·헤드·넣고 빼기, 하드 접근, 카세트 모터·읽기 소리, 도트 프린터, 카트리지·리셋.
//!
//! 9.0.23 `MSX_CH_IO` 는 플로피 모터(120·240 Hz + 잡음)와 헤드 걸음만 냈다. 여기는 나머지 소리를 더했다.
//!
//! - 일이 일어난 만큼 "밀린 몫"을 쌓고 소리로 흘려 낸다 (BIOS 가 테이프·인쇄를 순식간에 끝내도 소리는 들리게). 몫에는 상한이 있다.
//! - 소리를 내보내지 않는 프레임(최대 속도)에는 `hold` 로 몫을 쓰지 않는다.
//! - 쉬는 중이면 표본을 하나도 만들지 않는다.

/// 켠 뒤 이 프레임 수 동안의 변화는 소리 내지 않는다 (기종을 차릴 때 꽂는 것들)
const WARMUP: u32 = 90;
/// 테이프 소리의 밀린 상한 (표본)
const TAPE_CAP: u32 = 48_000 * 2;
/// 테이프 바이트 하나의 소리 길이 (표본)
const TAPE_BYTE: u32 = 90;
/// 인쇄 글자의 밀린 상한
const PRN_CAP: u32 = 360;
/// 인쇄 글자 하나의 길이 (표본, 6 ms)
const PRN_CHAR: u32 = 288;

/// 동작음을 위해 세는 값. 저장하지 않고 기계 상태 비교에도 안 나타난다
#[derive(Clone, Copy, Default)]
pub struct Tally(pub u32);

impl core::fmt::Debug for Tally {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Tally")
    }
}

impl Tally {
    pub fn add(&mut self) {
        self.0 = self.0.wrapping_add(1);
    }
}

/// 이번 프레임의 I-O 상태 (세는 값은 누적 — 앞 프레임과의 차이를 씀)
#[derive(Clone, Copy, Default)]
pub struct IoNow {
    pub motor: bool,
    pub head: [i32; 2],
    pub disk_in: [bool; 2],
    /// 플로피를 모터 없이 읽고 쓴 섹터 수 (가상 하드 드라이버의 A:·B:)
    pub fd_acc: u32,
    pub hd_acc: u32,
    pub tape_motor: bool,
    pub tape_pos: usize,
    pub carts: u8,
    pub resets: u32,
    pub prn_chars: u32,
    pub prn_lines: u32,
    pub prn_returns: u32,
}

#[derive(Clone, Default)]
pub struct IoSnd {
    frames: u32,
    last: IoNow,
    rng: u32,
    motor_lv: i32,
    hum: u32,
    steps: u32,
    step_gap: u32,
    click: u32,
    hd_ticks: u32,
    hd_gap: u32,
    hd_click: u32,
    clunk: u32,
    clunks: u32,
    tape_lead: u32,
    tape_q: u32,
    tape_ph: u32,
    tape_bit: u32,
    prn_chars: u32,
    prn_lines: u32,
    prn_returns: u32,
    prn_t: u32,
    prn_kind: u8,
}

// 소리 흐름의 일시 값이라 저장하지 않고, 기계 상태 비교에도 안 나타난다
impl core::fmt::Debug for IoSnd {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("IoSnd")
    }
}

impl IoSnd {
    /// 프레임의 상태를 받아 밀린 몫에 더한다
    pub fn observe(&mut self, now: IoNow) {
        let old = core::mem::replace(&mut self.last, now);
        if self.frames < WARMUP {
            self.frames += 1;
            return;
        }
        for d in 0..2 {
            let moved = now.head[d].abs_diff(old.head[d]).min(60);
            self.steps = (self.steps + moved).min(90);
            if now.disk_in[d] != old.disk_in[d] {
                self.clunks = (self.clunks + 1).min(3);
            }
        }
        self.steps = (self.steps + now.fd_acc.wrapping_sub(old.fd_acc).min(8)).min(90);
        self.hd_ticks = (self.hd_ticks + now.hd_acc.wrapping_sub(old.hd_acc).min(24)).min(48);
        if now.tape_motor != old.tape_motor {
            self.click = 240;
            if now.tape_motor {
                self.tape_lead = 12_000;
            }
        }
        let bytes = u32::try_from(now.tape_pos.saturating_sub(old.tape_pos)).unwrap_or(u32::MAX);
        if now.tape_motor || old.tape_motor {
            self.tape_q = self.tape_q.saturating_add(bytes.saturating_mul(TAPE_BYTE)).min(TAPE_CAP);
        }
        if now.carts != old.carts {
            self.clunks = (self.clunks + 1).min(3);
        }
        if now.resets != old.resets {
            self.click = 240;
        }
        let add = |q: &mut u32, a: u32, b: u32, cap: u32| *q = q.saturating_add(a.wrapping_sub(b).min(cap)).min(cap);
        add(&mut self.prn_chars, now.prn_chars, old.prn_chars, PRN_CAP);
        add(&mut self.prn_lines, now.prn_lines, old.prn_lines, 24);
        add(&mut self.prn_returns, now.prn_returns, old.prn_returns, 8);
    }

    /// 채널 음량이 0 인 동안: 밀린 몫을 버린다 (음량을 올렸을 때 지난 일이 뒤늦게 들리지 않게)
    pub fn hush(&mut self) {
        let (frames, last, rng) = (self.frames, self.last, self.rng);
        *self = IoSnd { frames, last, rng, ..IoSnd::default() };
        self.last.motor = false;
    }

    /// 낼 소리가 남아 있거나 모터가 도는가
    pub fn busy(&self) -> bool {
        self.last.motor
            || self.motor_lv > 0
            || self.steps | self.click | self.hd_ticks | self.hd_click | self.clunk | self.clunks != 0
            || self.tape_lead | self.tape_q != 0
            || self.prn_chars | self.prn_lines | self.prn_returns | self.prn_t != 0
    }

    fn noise(&mut self) -> i32 {
        self.rng = self.rng.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        ((self.rng >> 16) & 0x7FF) as i32 - 1024
    }

    /// 표본 하나 (48 kHz, 음량 100 % 값). `i` 는 프레임 안 자리(모터 켜고 끄기를 천천히)
    pub fn sample(&mut self, i: usize) -> i32 {
        let nz = self.noise();
        let mut v = 0;
        // 플로피 모터
        if i & 15 == 0 {
            let target = if self.last.motor { 256 } else { 0 };
            self.motor_lv += (target - self.motor_lv).clamp(-2, 2);
        }
        if self.motor_lv > 0 {
            self.hum = self.hum.wrapping_add(120 * 89_478); // 2^32 / 48000
            v += ((tri(self.hum) * 6 + tri(self.hum.wrapping_mul(2)) * 3 + nz / 8) * self.motor_lv) >> 8;
        }
        // 헤드 걸음 (3 ms 마다)
        if self.step_gap > 0 {
            self.step_gap -= 1;
        } else if self.steps > 0 {
            self.steps -= 1;
            self.step_gap = 144;
        }
        if self.steps > 0 || self.step_gap > 24 {
            let k = self.step_gap.saturating_sub(24) as i32;
            v += nz * 5 * k / 120;
        }
        // 하드: 짧고 높은 톡톡
        if self.hd_gap > 0 {
            self.hd_gap -= 1;
        } else if self.hd_ticks > 0 {
            self.hd_ticks -= 1;
            self.hd_click = 60;
            self.hd_gap = 260 + (self.rng >> 20) % 500;
        }
        if self.hd_click > 0 {
            self.hd_click -= 1;
            let edge = if self.hd_click & 4 == 0 { 700 } else { -700 };
            v += (edge + nz / 2) * self.hd_click as i32 / 60 * 2;
        }
        // 모터·리셋 단추의 찰칵
        if self.click > 0 {
            self.click -= 1;
            v += nz * 3 * self.click as i32 / 240;
        }
        // 넣고 빼기의 철컥 (두 번 부딪힘)
        if self.clunk == 0 && self.clunks > 0 {
            self.clunks -= 1;
            self.clunk = 2400;
        }
        if self.clunk > 0 {
            self.clunk -= 1;
            let t = 2400 - self.clunk;
            let env = if t < 900 { 900 - t } else if t >= 1500 { self.clunk * 2 / 3 } else { 0 };
            v += (tri(t.wrapping_mul(150 * 89_478)) * 20 + nz) * env as i32 / 450;
        }
        v + self.tape_sample() + self.printer_sample(nz)
    }

    /// 카세트: 먼저 긴 2400 Hz, 그 뒤 0 = 1200 Hz 한 번 · 1 = 2400 Hz 두 번 (1200 baud)
    fn tape_sample(&mut self) -> i32 {
        let hz = if self.tape_lead > 0 {
            self.tape_lead -= 1;
            2400
        } else if self.tape_q > 0 {
            if self.tape_q.is_multiple_of(40) {
                self.tape_bit = (self.rng >> 27) & 1;
            }
            self.tape_q -= 1;
            if self.tape_bit == 1 { 2400 } else { 1200 }
        } else {
            return 0;
        };
        self.tape_ph = self.tape_ph.wrapping_add(hz * 89_478);
        if self.tape_ph >> 31 == 0 { 800 } else { -800 }
    }

    /// 도트 프린터: 글자 = 핀 소리, 줄 넘김 = 드르륵, 머리 되돌림 = 지익
    fn printer_sample(&mut self, nz: i32) -> i32 {
        if self.prn_t == 0 {
            (self.prn_kind, self.prn_t) = if self.prn_chars > 0 {
                self.prn_chars -= 1;
                (1, PRN_CHAR)
            } else if self.prn_returns > 0 {
                self.prn_returns -= 1;
                (3, 4800)
            } else if self.prn_lines > 0 {
                self.prn_lines -= 1;
                (2, 3600)
            } else {
                return 0;
            };
        }
        self.prn_t -= 1;
        let t = self.prn_t;
        match self.prn_kind {
            // 핀이 1 ms 마다 두드림
            1 => {
                if t % 48 > 30 { nz * 2 } else { nz / 8 }
            }
            2 => {
                let gate = if t % 400 > 200 { 3 } else { 1 };
                (tri(t.wrapping_mul(180 * 89_478)) * 8 + nz / 3) * gate / 2
            }
            _ => {
                let hz = 500 + (4800 - t) / 8;
                tri(t.wrapping_mul(hz.wrapping_mul(89_478))) * 9 + nz / 6
            }
        }
    }
}

/// 삼각파 (−64 … 64), `ph` 는 한 바퀴 = 2^32
fn tri(ph: u32) -> i32 {
    let p = (ph >> 24) as i32;
    if p < 64 { p } else if p < 192 { 128 - p } else { p - 256 }
}


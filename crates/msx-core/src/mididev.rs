// made in Kim.T.W. 수정일 : 2026-12-30
//! MIDI 기계 틀 (9.0.23 `src/mididev.c`·`mididev.h`, 5.2.50~5.3.49) — "MSX 의 MIDI OUT 단자에 실제 MIDI 기계를 꽂는다".
//!
//! 단자에 꽂힌 기계 목록(최대 [`MIDI_DEV_MAX`])이 있고, MSX 가 보낸 MIDI 바이트는 채널별로(기계마다 받는 채널 비트) 꽂힌 기계 모두에게 간다
//! (실기의 THRU + Rx 채널). 기계 종류는 표 한 줄([`DEV_CLASS`]).
//! - 소프트웨어 음원 기계(MT-32/CM-32L·GM·SC-55): 기계 `i` 는 음원 인스턴스 `i` — 바이트는 [`MidiBus::feed`] 의 `out(i, b)` 로 나간다.
//! - 바깥 기계(USB MIDI 장치·`.mid` 녹음기): 바이트를 큐에 모아 두고 껍데기가 프레임마다 가져감([`MidiBus::take`]).
//! - 곡이 보낸 설정(SysEx·음색·CC·벤드)을 기억해 두었다가 새로 켜진 음원에 다시 보냄([`MidiBus::replay`], 5.3.49).
//!
//! 그 밖에 이 파일에 둔 순수 계산(9.0.23 프런트엔드 조각, 바이트까지 같음):
//! - INI `MidiDev=종류,설정,받는채널,음량,좌우,끄기,단자` 한 줄 ([`DevCfg`], `fe.c` 쓰기·읽기)
//! - USB MIDI 로 보낼 때의 Note On 세기 비율 ([`MidiVel`], `midipkt.h midivel_feed`)
//! - `.mid` 녹음기 ([`MidiRec`], `fe_prn.inc midi_frame`·`midi_flush` — SMF 형식 0, 500 틱 = 1 ms)
//!
//! 롬 이름(`rom_ctl`·`rom_pcm`, MT-32 기계마다)은 이 판에 없다 — MT-32·SC-55 엔진은 하나씩이고 롬은 껍데기가 고른다.

use crate::gmsynth::GmMode;

/// 기계 종류 (INI 저장 번호 — 9.0.23 `MDK_*`, 바꾸지 않고 뒤에만 붙임)
pub const MDK_NONE: u8 = 0;
pub const MDK_MT32: u8 = 1;
pub const MDK_GM: u8 = 2;
pub const MDK_USB: u8 = 3;
pub const MDK_FILE: u8 = 4;
/// Roland SC-55 계열 (opt 0 실기 롬 Nuked-SC55, 1 GS SoundFont)
pub const MDK_GS: u8 = 5;
pub const MDK_N: u8 = 6;

/// 꽂을 수 있는 기계 수 (= 음원 인스턴스 0~3, 인스턴스 4 는 기계 틀이 없을 때의 소프트웨어 음원 한 대)
pub const MIDI_DEV_MAX: usize = 4;
/// 설정·화면에서 실제로 꽂을 수 있는 기계 수 — 마스터님 결정 12/10: 두 대까지 (9.0.23 은 4 대).
/// 롬 음원을 여러 대 꽂아 코어가 모자란 PC 에서 MSX 가 늦어지는 일을 막는다. 안쪽 틀(`MIDI_DEV_MAX`)은 9.0.23 과 같은 대조 시험을 위해 그대로 둔다.
pub const MIDI_PLUG_MAX: usize = 2;
/// 바깥 기계 큐 크기
pub const MIDI_DEV_Q: usize = 1024;

/// MSX 쪽 MIDI OUT 단자 (바이트의 출처). 기계는 한 단자에 꽂히거나 모든 단자의 것을 받음 (`MDP_ANY`, 기본)
pub const MDP_MSXMIDI: u8 = 0;
pub const MDP_SFG: u8 = 1;
/// Philips NMS-1205 Music Module (MC6850)
pub const MDP_MM: u8 = 2;
pub const MDP_ANY: u8 = 255;

/// 기계 종류 표 한 줄 (9.0.23 `MidiDevClass`)
#[derive(Clone, Copy, Debug)]
pub struct DevClass {
    /// INI 글자
    pub key: &'static str,
    /// 긴 이름 (설정 창)
    pub name: &'static str,
    /// 짧은 이름 (믹서 띠)
    pub short_name: &'static str,
    /// 소프트웨어 음원 (gmsynth·롬 음원이 소리)
    pub soft: bool,
    /// 설정값(opt) 가짓수
    pub nopt: u8,
}

/// 9.0.23 `midi_dev_class`
pub const DEV_CLASS: [DevClass; MDK_N as usize] = [
    DevClass { key: "NONE", name: "-", short_name: "-", soft: false, nopt: 0 },
    DevClass { key: "MT32", name: "Roland MT-32 / CM-32L", short_name: "MT-32", soft: true, nopt: 3 },
    DevClass { key: "GM", name: "GM Sound Module", short_name: "GM", soft: true, nopt: 2 },
    DevClass { key: "USB", name: "USB MIDI Device", short_name: "USB", soft: false, nopt: 0 },
    DevClass { key: "FILE", name: "MIDI File Recorder (.mid)", short_name: "REC", soft: false, nopt: 0 },
    DevClass { key: "SC55", name: "Roland SC-55 (ROM / GS SoundFont)", short_name: "SC-55", soft: true, nopt: 2 },
];

/// 종류 번호 → 표 줄 (범위 밖은 NONE)
pub fn class(kind: u8) -> &'static DevClass {
    &DEV_CLASS[if kind < MDK_N { usize::from(kind) } else { 0 }]
}

/// 단자에 꽂힌 기계 하나 (9.0.23 `MidiDev`)
#[derive(Clone, Debug)]
pub struct MidiDev {
    /// `MDK_*` (`MDK_NONE` = 빈 자리)
    pub kind: u8,
    /// 종류별 설정 (MT-32: 0 MT-32 1 CM-32L 2 CM-64(CM-32L + CM-32P, 2026-12-28), GM: 0 SoundFont(없으면 FM) 1 FM, GS: 0 SC-55 실기 롬(없으면 FM) 1 GS SoundFont)
    pub opt: u8,
    /// 음량 0~100 (= 전면창 GAIN, 100 = 0 dB). 기기마다 크기 맞춤([`crate::level`] 표)을 한 뒤에 곱하므로, INI 에 저장된 값은 "맞춘 크기에서 몇 dB" 로 뜻이 그대로다 (2026-12-13)
    pub vol: u8,
    pub mute: bool,
    /// −100~100
    pub pan: i8,
    /// 받는 채널 비트 (비트 n = 채널 n+1). 0xFFFF = 모두 (THRU)
    pub rx_mask: u16,
    /// 지난 프레임의 `rx_mask` (끈 채널을 알아채려고 — [`MidiBus::closed`])
    rx_was: u16,
    /// 소프트웨어 기계: 지금 음원 인스턴스를 움직이는 기계
    pub active: bool,
    /// 꽂힌 단자 `MDP_*` (`MDP_ANY` = 모든 단자)
    pub port: u8,
    /// 이번 프레임 최대 진폭 (믹서 계기)
    pub lvl: u16,
    /// 채널마다 받은 Note On 수 (MIDI 믹서 창의 불)
    pub ch_on: [u16; 16],
    /// 이 기계가 마지막으로 받은 채널 상태 바이트 (실행 상태 거르기)
    run: u8,
    sx: [u8; 80],
    sxn: u8,
    sx_over: bool,
    /// MT-32 표시 글자(20) / SC-55 글자(32), 0 끝
    pub lcd: [u8; 33],
    /// SC-55 점 그림 16x16 (비트 15 = 왼쪽)
    pub dot: [u16; 16],
    /// 바뀔 때마다 +1
    pub lcd_seq: u16,
    pub dot_seq: u16,
    /// 받은 바이트 수
    pub bytes: u32,
    q: [u8; MIDI_DEV_Q],
    qt: [u32; MIDI_DEV_Q],
    qn: u16,
}

impl MidiDev {
    /// 버스를 거치지 않고 음원에 바로 넣은 뒤: 이 기계가 본 상태를 모른다고 적어, 다음 자료 바이트 앞에 상태를 다시 붙이게 한다
    pub fn forget_run(&mut self) {
        self.run = 0;
    }

    pub const fn new() -> Self {
        Self {
            kind: MDK_NONE,
            opt: 0,
            vol: 0,
            mute: false,
            pan: 0,
            rx_mask: 0,
            rx_was: 0,
            active: false,
            port: 0,
            lvl: 0,
            ch_on: [0; 16],
            run: 0,
            sx: [0; 80],
            sxn: 0,
            sx_over: false,
            lcd: [0; 33],
            dot: [0; 16],
            lcd_seq: 0,
            dot_seq: 0,
            bytes: 0,
            q: [0; MIDI_DEV_Q],
            qt: [0; MIDI_DEV_Q],
            qn: 0,
        }
    }

    /// 표시 글자 (0 앞까지)
    pub fn lcd_text(&self) -> &str {
        let n = self.lcd.iter().position(|&c| c == 0).unwrap_or(self.lcd.len());
        core::str::from_utf8(&self.lcd[..n]).unwrap_or("")
    }

    /// 바깥 기계 큐에 쌓인 바이트 수
    pub fn queued(&self) -> usize {
        usize::from(self.qn)
    }

    /// 9.0.23 `midibus_gm_mode`: 소프트웨어 기계가 바라는 음원 방식 (아니면 `Off`)
    pub fn gm_mode(&self) -> GmMode {
        if !class(self.kind).soft {
            return GmMode::Off;
        }
        match self.kind {
            MDK_MT32 => GmMode::Mt32,
            MDK_GS => {
                if self.opt != 0 {
                    GmMode::Sf2
                } else {
                    GmMode::Sc55
                }
            }
            _ => {
                if self.opt != 0 {
                    GmMode::Fm
                } else {
                    GmMode::Sf2
                }
            }
        }
    }

    /// 9.0.23 `midibus_sysex_done`: 받은 SysEx 하나 풀기 (화면 글자·점 그림). `sx` 는 F0 다음부터 F7 앞까지.
    /// MT-32/CM-32L 글자 `41 dd 16 12 20 00 00 <20자> cs`, SC-55 글자 `41 dd 45 12 10 00 00 <32자> cs`, SC-55 점 그림 `41 dd 45 12 10 01 00 <64> cs`
    fn sysex_done(&mut self) {
        let n = usize::from(self.sxn);
        let x = &self.sx;
        if n < 9 || x[0] != 0x41 || x[3] != 0x12 {
            return;
        }
        let dlen = n - 8;
        let dat = &x[7..n];
        let txt = |c: u8| if (0x20..0x7F).contains(&c) { c } else { b' ' };
        if self.kind == MDK_MT32 && x[2] == 0x16 && x[4] == 0x20 && x[5] == 0 && x[6] == 0 {
            let k = dlen.min(20);
            for i in 0..k {
                self.lcd[i] = txt(dat[i]);
            }
            self.lcd[k] = 0;
            self.lcd_seq = self.lcd_seq.wrapping_add(1);
        } else if self.kind == MDK_GS && x[2] == 0x45 && x[4] == 0x10 && x[6] == 0 {
            if x[5] == 0 {
                let k = dlen.min(32);
                for i in 0..k {
                    self.lcd[i] = txt(dat[i]);
                }
                self.lcd[k] = 0;
                self.lcd_seq = self.lcd_seq.wrapping_add(1);
            } else if x[5] == 1 && dlen >= 64 {
                for r in 0..16 {
                    let mut v = 0u16;
                    for g in 0..4 {
                        let b = dat[g * 16 + r];
                        let w = if g < 3 { 5 } else { 1 };
                        for c in 0..w {
                            if b & (0x10 >> c) != 0 {
                                v |= 0x8000 >> (g * 5 + c);
                            }
                        }
                    }
                    self.dot[r] = v;
                }
                self.dot_seq = self.dot_seq.wrapping_add(1);
            }
        }
    }

    fn push_q(&mut self, b: u8, t: u32) {
        if usize::from(self.qn) < MIDI_DEV_Q {
            self.q[usize::from(self.qn)] = b;
            self.qt[usize::from(self.qn)] = t;
            self.qn += 1;
        }
    }
}

impl Default for MidiDev {
    fn default() -> Self {
        Self::new()
    }
}

const SH_LOG: usize = 32768;
const SH_MSG: usize = 1024;

/// 5.3.49: 곡이 보낸 설정 기억 (9.0.23 `sh`)
#[derive(Clone, Debug)]
struct Shadow {
    /// −1 = 안 받음
    cc: [[i16; 128]; 16],
    prog: [i16; 16],
    bend: [i16; 16],
    /// 끝낸 SysEx 메시지들 (F0 … F7) 순서대로
    log: [u8; SH_LOG],
    logn: usize,
    cur: [u8; SH_MSG],
    curn: usize,
    curok: bool,
    /// 채널 메시지의 첫 자료 바이트
    first: u8,
    inited: bool,
}

impl Shadow {
    const fn new() -> Self {
        Self { cc: [[0; 128]; 16], prog: [0; 16], bend: [0; 16], log: [0; SH_LOG], logn: 0, cur: [0; SH_MSG], curn: 0, curok: false, first: 0, inited: false }
    }

    fn clear(&mut self) {
        for c in 0..16 {
            self.cc[c] = [-1; 128];
            self.prog[c] = -1;
            self.bend[c] = -1;
        }
        self.logn = 0;
        self.curn = 0;
        self.curok = false;
        self.inited = true;
    }

    /// GM·GS·MT-32 리셋이면 그 전 설정은 버림 (9.0.23 `sh_is_reset`)
    fn is_reset(x: &[u8]) -> bool {
        let n = x.len();
        (n >= 6 && x[1] == 0x7E && x[3] == 0x09 && (x[4] == 0x01 || x[4] == 0x02))
            || (n >= 11 && x[1] == 0x41 && x[3] == 0x42 && x[4] == 0x12 && x[5] == 0x40 && x[6] == 0x00 && x[7] == 0x7F)
            || (n >= 10 && x[1] == 0x41 && x[3] == 0x16 && x[4] == 0x12 && x[5] == 0x7F && x[6] == 0x00 && x[7] == 0x00)
    }

    fn sysex_end(&mut self) {
        if self.curok && self.curn >= 4 {
            if Self::is_reset(&self.cur[..self.curn]) {
                // 9.0.23: sh_clear 가 curn 도 0 으로 — 리셋 메시지 자신도 기억에 남지 않음 (아래 복사는 0 바이트)
                self.clear();
            }
            while self.logn + self.curn > SH_LOG {
                // 모자라면 오래된 메시지부터 통째로 버림
                let mut k = 1;
                while k < self.logn && self.log[k - 1] != 0xF7 {
                    k += 1;
                }
                if k >= self.logn {
                    self.logn = 0;
                    break;
                }
                self.log.copy_within(k..self.logn, 0);
                self.logn -= k;
            }
            if self.logn + self.curn <= SH_LOG {
                let (a, b) = (self.logn, self.curn);
                self.log[a..a + b].copy_from_slice(&self.cur[..b]);
                self.logn += b;
            }
        }
        self.curn = 0;
        self.curok = false;
    }

    fn feed(&mut self, b: u8, ch: i32, idx: i32, status: u8) {
        if !self.inited {
            self.clear();
        }
        if b == 0xF0 {
            self.curn = 0;
            self.curok = true;
            self.cur[0] = b;
            self.curn = 1;
            return;
        }
        if b == 0xF7 {
            if self.curok && self.curn < SH_MSG {
                self.cur[self.curn] = b;
                self.curn += 1;
            }
            self.sysex_end();
            return;
        }
        if b >= 0xF8 {
            return;
        }
        if self.curok {
            if b & 0x80 == 0 {
                if self.curn < SH_MSG {
                    self.cur[self.curn] = b;
                    self.curn += 1;
                } else {
                    self.curok = false;
                }
            } else {
                self.curok = false;
            }
            return;
        }
        if ch < 0 || b & 0x80 != 0 {
            return;
        }
        let c = ch as usize;
        match status & 0xF0 {
            0xC0 => self.prog[c] = i16::from(b),
            0xB0 => {
                if idx == 0 {
                    self.first = b;
                } else {
                    self.cc[c][usize::from(self.first & 127)] = i16::from(b);
                }
            }
            0xE0 => {
                if idx == 0 {
                    self.first = b;
                } else {
                    self.bend[c] = i16::from(self.first) | (i16::from(b) << 7);
                }
            }
            _ => {}
        }
    }
}

/// 단자 하나와 꽂힌 기계들 (9.0.23 `MidiBus` + 설정 기억 `sh`). 약 60 KiB — 스택에 만들지 말 것 (`new` 는 `const fn`).
#[derive(Clone, Debug)]
pub struct MidiBus {
    pub dev: [MidiDev; MIDI_DEV_MAX],
    pub n: usize,
    /// 단자에 흐르는 실행 상태 (채널 가르기용)
    run: u8,
    /// SysEx 안
    sysex: bool,
    /// 다음 자료 바이트의 차례 (0·1)
    dat1: i8,
    /// 꺼 둔 MIDI OUT 단자 (비트 = `MDP_*`, 0 = 모두 켬): 꺼진 단자에서 온 바이트는 꽂힌 기계에 안 감.
    /// 단자 상태 읽기·곡 설정 기억(`sh`)은 그대로 이어서 — 다시 켜면 기계가 상태를 먼저 받음
    pub jack_off: u8,
    /// 자리가 바뀐 칸 (비트 = 칸, 빼기·맞바꾸기) — `Msx::midi_apply` 가 그 칸의 음원을 비우고 곡 설정을 다시 보낸 뒤 0 으로
    /// (2026-12-28: 전에는 옮겨 온 기계가 옛 주인의 울리던 음·음색을 물려받았음)
    pub moved: u8,
    sh: Shadow,
}

impl Default for MidiBus {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiBus {
    pub const fn new() -> Self {
        Self {
            dev: [MidiDev::new(), MidiDev::new(), MidiDev::new(), MidiDev::new()],
            n: 0,
            run: 0,
            sysex: false,
            dat1: 0,
            jack_off: 0,
            moved: 0,
            sh: Shadow::new(),
        }
    }

    /// 꽂힌 기계들
    pub fn devs(&self) -> &[MidiDev] {
        &self.dev[..self.n]
    }

    /// 소프트웨어 기계는 모두 active — 기계 i 는 음원 인스턴스 i (9.0.23 `soft_pick`)
    fn soft_pick(&mut self) {
        for d in self.dev[..self.n].iter_mut() {
            d.active = class(d.kind).soft;
        }
    }

    /// 기계 모두 뺌 (9.0.23 `midibus_clear` — 단자 상태도 처음으로. 곡이 보낸 설정 기억은 따로 있어 그대로)
    pub fn clear(&mut self) {
        for d in self.dev.iter_mut() {
            *d = MidiDev::new();
        }
        self.n = 0;
        self.run = 0;
        self.sysex = false;
        self.dat1 = 0;
    }

    /// 끝에 꽂음 (자리 번호, 자리 없음·틀린 종류 = `None`). 받는 채널 = 모두, 음량 100, 단자 = 모두 (9.0.23 `midibus_plug`)
    pub fn plug(&mut self, kind: u8, opt: u8) -> Option<usize> {
        if kind == MDK_NONE || kind >= MDK_N || self.n >= MIDI_DEV_MAX {
            return None;
        }
        let i = self.n;
        let d = &mut self.dev[i];
        *d = MidiDev::new();
        d.kind = kind;
        d.opt = opt;
        d.vol = 100;
        d.rx_mask = 0xFFFF;
        d.port = MDP_ANY;
        self.n += 1;
        self.soft_pick();
        Some(i)
    }

    /// 9.0.23 `midibus_unplug`: 뒤 기계를 앞으로 당긴다 (음원 인스턴스 자리는 부르는 쪽이 다시 맞춤 — `Msx::midi_apply`)
    pub fn unplug(&mut self, i: usize) {
        if i >= self.n {
            return;
        }
        for k in i..self.n {
            self.moved |= 1 << k;
        }
        self.dev[i..self.n].rotate_left(1);
        self.n -= 1;
        self.dev[self.n] = MidiDev::new();
        self.soft_pick();
    }

    /// 두 자리를 바꾼다 (MIDI 탭의 순서 바꾸기 — 9.0.23 `fe_miditab.inc` 의 맞바꾸기)
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < self.n && b < self.n && a != b {
            self.dev.swap(a, b);
            self.moved |= 1 << a | 1 << b;
        }
    }

    /// 그 종류 첫 기계 (9.0.23 `midibus_find`)
    pub fn find(&self, kind: u8) -> Option<usize> {
        self.dev[..self.n].iter().position(|d| d.kind == kind)
    }

    /// 첫 소프트웨어 기계 번호 (9.0.23 `midibus_soft`)
    pub fn soft(&self) -> Option<usize> {
        self.dev[..self.n].iter().position(|d| d.active)
    }

    /// 바이트 하나 (9.0.23 `midibus_feed`): 채널 메시지(8x~Ex)는 그 채널을 받는 기계에만, 시스템(F0~FF)·SysEx 안 바이트는 모두에게.
    /// 소프트웨어 기계 `i` 에 갈 바이트는 `out(i, b)`. `t` = 프레임 안 시각(바깥 기계 큐에 함께). (9.0.23 의 GT 기본 음원 길은 뺌 — GT 에는 내장 MIDI 음원이 없음)
    pub fn feed(&mut self, b: u8, t: u32, src: u8, out: &mut dyn FnMut(usize, u8)) {
        let (mut ch, mut idx) = (-1i32, -1i32);
        if b >= 0xF8 {
        } else if b == 0xF0 {
            self.sysex = true;
            self.run = 0;
        } else if b == 0xF7 {
            self.sysex = false;
        } else if b >= 0xF1 {
            // F7 없이 끝난 SysEx 도 여기서 닫는다 (상태 바이트는 SysEx 를 끝냄, 2026-12-13 점검 16번)
            self.sysex = false;
            self.run = 0;
        } else if b & 0x80 != 0 {
            self.sysex = false;
            self.run = b;
            ch = i32::from(b & 0x0F);
            self.dat1 = 0;
        } else if self.sysex {
        } else if self.run != 0 {
            ch = i32::from(self.run & 0x0F);
            idx = i32::from(self.dat1);
            let hi = self.run & 0xF0;
            self.dat1 = if hi == 0xC0 || hi == 0xD0 { 0 } else { i8::from(idx == 0) };
        }
        self.sh.feed(b, ch, idx, self.run);
        let (run, sysex) = (self.run, self.sysex);
        if src < 8 && self.jack_off >> src & 1 != 0 {
            return; // 꺼 둔 단자: 기계에는 안 보냄
        }
        for (i, d) in self.dev[..self.n].iter_mut().enumerate() {
            if d.port != MDP_ANY && d.port != src {
                continue;
            }
            if ch >= 0 && d.rx_mask & (1u16 << ch) == 0 {
                continue;
            }
            let soft = class(d.kind).soft;
            if ch >= 0 && b & 0x80 == 0 && d.run != run {
                // 이 기계는 상태를 못 봤음 → 상태 먼저
                d.run = run;
                if d.active {
                    out(i, run);
                } else if !soft {
                    d.push_q(run, t);
                }
            }
            if ch >= 0 && b & 0x80 != 0 {
                d.run = b;
            }
            if idx == 1 && run & 0xF0 == 0x90 && b != 0 {
                d.ch_on[ch as usize] = d.ch_on[ch as usize].wrapping_add(1);
            }
            d.bytes = d.bytes.wrapping_add(1);
            if d.active {
                if b == 0xF0 {
                    d.sxn = 0;
                    d.sx_over = false;
                } else if b == 0xF7 {
                    if !d.sx_over {
                        d.sysex_done();
                    }
                    d.sxn = 0;
                } else if sysex && b & 0x80 == 0 {
                    if usize::from(d.sxn) < d.sx.len() {
                        d.sx[usize::from(d.sxn)] = b;
                        d.sxn += 1;
                    } else {
                        d.sx_over = true;
                    }
                }
                out(i, b);
            } else if !soft {
                d.push_q(b, t);
            }
        }
    }

    /// 바깥 기계(USB·녹음기) 한 대의 큐에 바이트를 바로 쌓는다 (MIDI 탭 시험음). 소프트웨어 기계이거나 없는 자리면 `false`, 큐가 모자라면 못 쌓은 만큼 버림
    pub fn push_dev(&mut self, i: usize, bytes: &[u8], t: u32) -> bool {
        match self.dev[..self.n].get_mut(i) {
            Some(d) if !class(d.kind).soft => {
                for &b in bytes {
                    d.push_q(b, t);
                }
                true
            }
            _ => false,
        }
    }

    /// 바깥 기계 큐 비우기 (9.0.23 `midibus_take`) — 옮긴 수
    pub fn take(&mut self, i: usize, out: &mut [u8], out_t: Option<&mut [u32]>) -> usize {
        if i >= self.n {
            return 0;
        }
        let d = &mut self.dev[i];
        let n = usize::from(d.qn).min(out.len());
        out[..n].copy_from_slice(&d.q[..n]);
        if let Some(ot) = out_t {
            let k = n.min(ot.len());
            ot[..k].copy_from_slice(&d.qt[..k]);
        }
        d.qn = 0;
        n
    }

    /// 기계 `i` 에서 지난번 뒤로 꺼진 받는 채널들. 프레임마다 한 번 부른다
    pub fn closed(&mut self, i: usize) -> u16 {
        let d = &mut self.dev[i];
        let off = d.rx_was & !d.rx_mask;
        d.rx_was = d.rx_mask;
        off
    }

    /// 5.3.49 `midibus_replay`: 새로 켜진·롬을 다시 읽은 음원 i 에 곡이 보낸 설정(SysEx 먼저, 그다음 받는 채널마다 뱅크·음색·CC·벤드)을 다시 보냄
    pub fn replay(&mut self, i: usize, out: &mut dyn FnMut(usize, u8)) {
        if i >= self.n || !self.sh.inited || !self.dev[i].active {
            return;
        }
        let sh = &self.sh;
        for &b in &sh.log[..sh.logn] {
            out(i, b);
        }
        let rx = self.dev[i].rx_mask;
        for c in 0..16 {
            if rx & (1 << c) == 0 {
                continue;
            }
            let cb = 0xB0 | c as u8;
            for k in [0usize, 32] {
                if sh.cc[c][k] >= 0 {
                    out(i, cb);
                    out(i, k as u8);
                    out(i, sh.cc[c][k] as u8);
                }
            }
            if sh.prog[c] >= 0 {
                out(i, 0xC0 | c as u8);
                out(i, sh.prog[c] as u8);
            }
            for (k, &v) in sh.cc[c].iter().enumerate().take(120).skip(1) {
                if k == 32 || k == 6 || k == 38 || (98..=101).contains(&k) || v < 0 {
                    continue;
                }
                out(i, cb);
                out(i, k as u8);
                out(i, v as u8);
            }
            if sh.bend[c] >= 0 {
                out(i, 0xE0 | c as u8);
                out(i, (sh.bend[c] & 127) as u8);
                out(i, (sh.bend[c] >> 7) as u8);
            }
        }
        self.dev[i].run = 0; // 다음 바이트는 상태부터
    }

    /// 지금 꽂힌 기계를 INI 줄 모음으로 (9.0.23 `settings_flush` 의 `MidiDev` 줄들)
    pub fn to_cfg(&self) -> DevList {
        let mut l = DevList::new();
        l.seen = true;
        for d in self.devs() {
            l.push(DevCfg { kind: d.kind, opt: d.opt, rx_mask: d.rx_mask, vol: d.vol, pan: d.pan, mute: d.mute, port: d.port });
        }
        l
    }

    /// INI 줄 모음대로 기계를 꽂는다 (9.0.23 `ini_parse_lines` 의 `MidiDev` — 첫 줄에서 단자를 비우고 차례로 꽂음)
    pub fn load_cfg(&mut self, l: &DevList) {
        self.clear();
        for c in l.items() {
            if let Some(i) = self.plug(c.kind, c.opt) {
                let d = &mut self.dev[i];
                if d.kind == MDK_GS && d.opt > 1 {
                    d.opt = 1; // 예전 SC-88·88Pro → GS SoundFont
                }
                d.rx_mask = c.rx_mask;
                d.vol = c.vol;
                d.pan = c.pan;
                d.mute = c.mute;
                d.port = c.port;
            }
        }
    }
}

/// 9.0.23 `ini_long`: 숫자가 없으면 0 (앞의 공백·부호 허용, 뒤의 글자는 무시)
fn ini_long(v: &str) -> i64 {
    let t = v.trim_start();
    let (neg, d) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let n = d.bytes().take_while(u8::is_ascii_digit).count();
    let x = d[..n.min(18)].parse::<i64>().unwrap_or(0);
    if neg { -x } else { x }
}

/// INI `MidiDev` 한 줄 (9.0.23 `MidiDev=종류,설정,받는채널,음량,좌우,끄기,단자`). 빠진 칸은 꽂을 때의 기본값.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevCfg {
    pub kind: u8,
    pub opt: u8,
    pub rx_mask: u16,
    pub vol: u8,
    pub pan: i8,
    pub mute: bool,
    pub port: u8,
}

impl DevCfg {
    /// 한 줄 값을 읽는다 (9.0.23: 칸은 쉼표로 최대 7, 칸마다 15 자까지, 종류는 글자가 똑같아야 함 — 모르는 종류는 `None`)
    pub fn parse(v: &str) -> Option<DevCfg> {
        let mut f: [&str; 7] = [""; 7];
        let mut nf = 0;
        for (i, p) in v.split(',').enumerate() {
            if i >= 7 {
                break;
            }
            // 9.0.23 은 칸마다 15 바이트까지만 담음
            let mut e = p.len().min(15);
            while !p.is_char_boundary(e) {
                e -= 1;
            }
            f[i] = &p[..e];
            nf = i + 1;
        }
        let kind = (1..MDK_N).find(|&t| f[0] == DEV_CLASS[usize::from(t)].key)?;
        let mut c = DevCfg { kind, opt: if nf > 1 { (ini_long(f[1]) & 0xFF) as u8 } else { 0 }, rx_mask: 0xFFFF, vol: 100, pan: 0, mute: false, port: MDP_ANY };
        if nf > 2 {
            c.rx_mask = ini_long(f[2]) as u16;
        }
        if nf > 3 {
            c.vol = ini_long(f[3]).clamp(0, 100) as u8;
        }
        if nf > 4 {
            c.pan = ini_long(f[4]).clamp(-100, 100) as i8;
        }
        if nf > 5 {
            c.mute = ini_long(f[5]) != 0;
        }
        if nf > 6 {
            let x = ini_long(f[6]);
            // 9.0.23 은 0·1 만 받아 Music Module(2)을 고른 것이 다시 켜면 "모든 단자"로 바뀌었음 — 단자 고르기에 있는 값은 모두 받는다 (2026-12-12)
            c.port = if x == i64::from(MDP_MSXMIDI) || x == i64::from(MDP_SFG) || x == i64::from(MDP_MM) { x as u8 } else { MDP_ANY };
        }
        Some(c)
    }

    /// 한 줄 값을 쓴다 (`MT32,0,1022,100,-20,0,255` 꼴) — 쓴 바이트 수
    pub fn write(&self, out: &mut [u8; 64]) -> usize {
        let mut n = 0;
        let mut put = |s: &[u8]| {
            for &b in s {
                if n < out.len() {
                    out[n] = b;
                    n += 1;
                }
            }
        };
        let num = |v: u32, b: &mut [u8; 10]| -> usize {
            let mut t = [0u8; 10];
            let (mut i, mut x) = (0, v);
            loop {
                t[i] = b'0' + (x % 10) as u8;
                i += 1;
                x /= 10;
                if x == 0 {
                    break;
                }
            }
            for k in 0..i {
                b[k] = t[i - 1 - k];
            }
            i
        };
        let mut nb = [0u8; 10];
        put(class(self.kind).key.as_bytes());
        for v in [u32::from(self.opt), u32::from(self.rx_mask), u32::from(self.vol)] {
            put(b",");
            let l = num(v, &mut nb);
            put(&nb[..l]);
        }
        put(b",");
        if self.pan < 0 {
            put(b"-");
        }
        let l = num(u32::from(self.pan.unsigned_abs()), &mut nb);
        put(&nb[..l]);
        put(b",");
        put(if self.mute { b"1" } else { b"0" });
        put(b",");
        let l = num(u32::from(self.port), &mut nb);
        put(&nb[..l]);
        n
    }
}

/// `MidiDev` 줄 모음. `seen` = INI 에 `MidiDev` 줄이 하나라도 있었음 (9.0.23 `ini_mididev_seen` — 있으면 예전 `MidiOutMode`·`MidiSynth` 보다 우선)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DevList {
    pub seen: bool,
    d: [DevCfg; MIDI_DEV_MAX],
    n: usize,
}

impl Default for DevList {
    fn default() -> Self {
        Self::new()
    }
}

impl DevList {
    pub const fn new() -> Self {
        const Z: DevCfg = DevCfg { kind: MDK_NONE, opt: 0, rx_mask: 0, vol: 0, pan: 0, mute: false, port: 0 };
        Self { seen: false, d: [Z; MIDI_DEV_MAX], n: 0 }
    }
    /// 9.0.23 과 같이 자리가 차면 버림
    pub fn push(&mut self, c: DevCfg) {
        if self.n < MIDI_DEV_MAX {
            self.d[self.n] = c;
            self.n += 1;
        }
    }
    pub fn items(&self) -> &[DevCfg] {
        &self.d[..self.n]
    }
    /// INI 의 `MidiDev=` 값 하나를 읽어 넣는다 (모르는 종류는 건너뜀 — 그래도 `seen`)
    pub fn parse_line(&mut self, v: &str) {
        self.seen = true;
        // 설정 파일에 세 줄 이상 있어도 앞의 두 대만
        if let Some(c) = DevCfg::parse(v)
            && self.n < MIDI_PLUG_MAX
        {
            self.push(c);
        }
    }
}

/// 3.7.0 USB MIDI 음량 = Note On 세기 비율 (9.0.23 `midipkt.h` `MidiVel`·`midivel_feed`). 실행 상태를 따라가며 Note On 의 둘째 자료 바이트만 바꿈.
/// `vol` 0 이면 세기 0 = Note Off, 그 밖에는 1 이상.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MidiVel {
    st: u8,
    idx: u8,
}

impl MidiVel {
    pub fn feed(&mut self, b: u8, vol: i32) -> u8 {
        if b >= 0xF8 {
            return b;
        }
        if b & 0x80 != 0 {
            self.st = if b < 0xF0 { b } else { 0 };
            self.idx = 0;
            return b;
        }
        if self.st == 0 {
            return b;
        }
        let hi = self.st & 0xF0;
        let need = if hi == 0xC0 || hi == 0xD0 { 1 } else { 2 };
        self.idx += 1;
        let mut b = b;
        if hi == 0x90 && self.idx == 2 && b != 0 && vol < 100 {
            let v = i32::from(b) * vol.max(0) / 100;
            b = if vol <= 0 { 0 } else { v.max(1) as u8 };
        }
        if self.idx >= need {
            self.idx = 0;
        }
        b
    }
}

/// `.mid` 녹음기가 모으는 최대 바이트 (9.0.23 `MIDI_MAX`)
pub const REC_MAX: usize = 32768;
/// 조용하면 저장하는 시간 (ms)
pub const REC_IDLE_MS: u32 = 5000;
/// SMF 를 만들 버퍼 최소 크기 (9.0.23 `P.scratch` 의 앞 1 MiB)
pub const SMF_BUF: usize = 1 << 20;
/// 녹음 폴더·확장자 (9.0.23 `next_free_name("Audio", "MIDI_", ".mid")`)
pub const REC_DIR: &str = "Audio";
pub const REC_EXT: &str = ".mid";

/// `.mid` 녹음기 (9.0.23 `fe_prn.inc` `midi_raw`·`midi_ms`·`midi_len`·`midi_last`·`midi_t0`). 약 160 KiB — 스택에 만들지 말 것.
#[derive(Clone, Debug)]
pub struct MidiRec {
    raw: [u8; REC_MAX],
    ms: [u32; REC_MAX],
    len: usize,
    last: u32,
    t0: u32,
}

impl Default for MidiRec {
    fn default() -> Self {
        Self::new()
    }
}

impl MidiRec {
    pub const fn new() -> Self {
        Self { raw: [0; REC_MAX], ms: [0; REC_MAX], len: 0, last: 0, t0: 0 }
    }

    /// 모은 바이트 수
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// 한 프레임 몫 (9.0.23 `midi_frame` 의 녹음기 부분): `b`·`t`(프레임 안 CPU 시각) = 녹음기 기계 큐에서 가져온 것, `now` = ms.
    /// 저장할 때가 됐으면(가득 참·5 초 조용함) `true` — 부르는 쪽이 [`MidiRec::smf`] 로 만들어 쓴다.
    pub fn frame(&mut self, b: &[u8], t: &[u32], now: u32) -> bool {
        if !b.is_empty() {
            if self.len == 0 {
                self.t0 = now;
            }
            for (i, &x) in b.iter().enumerate() {
                if self.len >= REC_MAX {
                    break;
                }
                self.raw[self.len] = x;
                self.ms[self.len] = now.wrapping_sub(self.t0).wrapping_add(t.get(i).copied().unwrap_or(0) / 3580);
                self.len += 1;
            }
            self.last = now;
            self.len >= REC_MAX
        } else {
            self.len > 0 && now.wrapping_sub(self.last) >= REC_IDLE_MS
        }
    }

    /// 모은 것을 SMF 형식 0(트랙 1, 4분음표 500 틱, 1 틱 = 1 ms)으로 `o`(≥ [`SMF_BUF`])에 만들고 비운다 (9.0.23 `midi_flush`). 0 = 모은 것 없음·버퍼 모자람.
    /// 실시간 메시지(F8~FF)와 시스템 공통은 버린다.
    pub fn smf(&mut self, o: &mut [u8]) -> usize {
        if self.len == 0 {
            return 0;
        }
        let n = self.len;
        self.len = 0;
        if o.len() < SMF_BUF {
            return 0;
        }
        smf_write(&self.raw[..n], &self.ms[..n], o)
    }
}

fn vlq(o: &mut [u8], v: u32) -> usize {
    let mut t = [0u8; 5];
    let mut n = 0;
    t[n] = (v & 0x7F) as u8;
    n += 1;
    let mut v = v >> 7;
    while v != 0 {
        t[n] = 0x80 | (v & 0x7F) as u8;
        n += 1;
        v >>= 7;
    }
    for i in 0..n {
        o[i] = t[n - 1 - i];
    }
    n
}

/// 9.0.23 `midi_flush` 의 SMF 만들기 (`o` ≥ [`SMF_BUF`]) — 파일 길이
pub fn smf_write(raw: &[u8], ms: &[u32], o: &mut [u8]) -> usize {
    let n = raw.len().min(ms.len());
    let cap = SMF_BUF - 64;
    o[..14].copy_from_slice(&[b'M', b'T', b'h', b'd', 0, 0, 0, 6, 0, 0, 0, 1, 0x01, 0xF4]);
    o[14..18].copy_from_slice(b"MTrk");
    let mut k = 22usize;
    let mut last = 0u32;
    let mut run = 0u8;
    let mut i = 0usize;
    while i < n && k < cap {
        let b = raw[i];
        if b >= 0xF8 {
            i += 1;
            continue;
        }
        // 시각이 앞 바이트보다 이르면(프레임 처리 시각이 흔들릴 때) 앞 시각에 맞춘다 — 음수 델타가 5 바이트 VLQ 로 적혀 파일이 깨지지 않게 (점검 17번)
        let t = ms[i].max(last);
        let status;
        if b & 0x80 != 0 {
            status = b;
            i += 1;
        } else {
            if run == 0 {
                i += 1;
                continue;
            }
            status = run;
        }
        if status == 0xF0 {
            let mut j = i;
            // F7 이 빠진 SysEx 는 다음 상태 바이트(실시간 F8~ 제외)에서 끝낸다 — 뒤 노트까지 SysEx 안으로 삼키지 않게 (점검 17번)
            while j < n && raw[j] != 0xF7 && !(raw[j] & 0x80 != 0 && raw[j] < 0xF8) && j - i < 4096 {
                j += 1;
            }
            let len = (j - i + 1) as u32;
            k += vlq(&mut o[k..], t.wrapping_sub(last));
            last = t;
            o[k] = 0xF0;
            k += 1;
            k += vlq(&mut o[k..], len);
            let mut q = i;
            while q < j && k < cap {
                o[k] = raw[q];
                k += 1;
                q += 1;
            }
            o[k] = 0xF7;
            k += 1;
            i = if j < n && raw[j] == 0xF7 { j + 1 } else { j };
            run = 0;
            continue;
        }
        let need = if status & 0xF0 == 0xC0 || status & 0xF0 == 0xD0 || status == 0xF1 || status == 0xF3 {
            1
        } else if status == 0xF6 || status == 0xF7 {
            0
        } else {
            2
        };
        if status >= 0xF1 {
            i += need;
            run = 0;
            continue;
        }
        if i + need > n {
            break;
        }
        if raw[i..i + need].iter().any(|&x| x & 0x80 != 0) {
            run = 0;
            continue;
        }
        k += vlq(&mut o[k..], t.wrapping_sub(last));
        last = t;
        o[k] = status;
        k += 1;
        for _ in 0..need {
            o[k] = raw[i];
            k += 1;
            i += 1;
        }
        run = status;
    }
    o[k..k + 4].copy_from_slice(&[0, 0xFF, 0x2F, 0]);
    k += 4;
    let tl = (k - 22) as u32;
    o[18..22].copy_from_slice(&tl.to_be_bytes());
    k
}

/// 녹음 파일 `k`(1~9999) 번째 후보 이름 `Audio/MIDI_0001.mid` (9.0.23 `next_free_name("Audio", "MIDI_", ".mid")`, 펌웨어·서비스 경로 꼴 `/`) — 쓴 바이트 수
pub fn rec_name(k: u32, out: &mut [u8]) -> Option<usize> {
    let mut n = 0usize;
    let mut put = |s: &[u8]| -> Option<()> {
        out.get_mut(n..n + s.len())?.copy_from_slice(s);
        n += s.len();
        Some(())
    };
    put(REC_DIR.as_bytes())?;
    put(b"/MIDI_")?;
    put(&[b'0' + (k / 1000 % 10) as u8, b'0' + (k / 100 % 10) as u8, b'0' + (k / 10 % 10) as u8, b'0' + (k % 10) as u8])?;
    put(REC_EXT.as_bytes())?;
    Some(n)
}


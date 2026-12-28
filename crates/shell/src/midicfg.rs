// made in Kim.T.W. 수정일 : 2026-12-28
//! MIDI 기계 설정과 프레임마다의 바깥 기계 출력 (E-18) — 9.0.23 `kernel/fe.c` 의 INI `MidiDev`·`MidiOutMode`, `midi_bus_from_ui`·`midi_ui_from_bus`,
//! `kernel/fe_prn.inc` 의 `midi_frame`(USB MIDI 장치로 보내기·`.mid` 녹음기). 기계 틀 자체는 `msx_core::mididev`.
//!
//! | 키 | 뜻 |
//! |---|---|
//! | `MidiDev` | 꽂힌 기계 한 대 `종류,설정,받는채널,음량,좌우,끄기,단자` (줄마다 한 대, 최대 4). 하나라도 있으면 아래 예전 키보다 우선 |
//! | `MidiModel` | 기종마다 마지막 설정 `GS기종번호,종류,설정,받는채널,음량,좌우,끄기,단자` (2026-12-12, 줄마다 한 기종, 최대 [`MODEL_MAX`]) — 그 기종을 다시 꽂거나 롬으로 고르면 되살림 (P256 Multi 의 기종별 설정처럼) |
//! | `MidiJackOff` | 꺼 둔 MIDI OUT 단자 비트 (0 MSX-MIDI · 1 SFG · 2 Music Module, 2026-12-12 — 전에는 저장 안 됨). 없으면 모두 켬 |
//! | `MidiOutMode` | 예전 판(3.5.4): 0 없음 · 1 소프트웨어 음원 · 2 USB MIDI 장치 · 3 `.mid` 파일 (틀리면 1) — `MidiDev` 가 없을 때 `MidiSynth` 와 함께 기계 하나로 |
//!
//! 설정 창(MIDI 탭·속성 창)은 [`MidiCfg`] 와 `msx_core::mididev::MidiBus` 의 `plug`·`unplug`·`swap` 을 쓰고, 바꾼 뒤 `Msx::midi_apply` 를 부른다.

use msx_core::mididev::{
    self, DevCfg, DevList, MDK_FILE, MDK_GM, MDK_GS, MDK_MT32, MDK_USB, MIDI_DEV_Q, MidiBus, MidiDev, MidiRec,
    MidiVel,
};

/// 기억하는 기종 수 (종류·설정·GS 기종 번호가 다르면 다른 기종)
pub const MODEL_MAX: usize = 24;

/// 기종 하나의 마지막 설정 (`set` = GS 진짜 롬일 때의 `Sc55Set`, 그 밖은 0)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelRec {
    pub set: u8,
    pub c: DevCfg,
}

/// 기계의 기종 구분: (종류, 설정, GS 기종 번호) — GS 진짜 롬(opt 0)만 `Sc55Set` 으로 나눈다
fn model_of(kind: u8, opt: u8, sc55_set: u8) -> (u8, u8, u8) {
    (kind, opt, if kind == MDK_GS && opt == 0 { sc55_set } else { 0 })
}

/// 설정 파일의 MIDI 기계 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiCfg {
    pub devs: DevList,
    /// 기종마다 마지막 설정 (`MidiModel` 줄들, 앞 `nmodels` 개)
    pub models: [ModelRec; MODEL_MAX],
    pub nmodels: usize,
    /// 꺼 둔 MIDI OUT 단자 비트 (`MidiJackOff`, 없으면 모두 켬)
    pub jack_off: Option<u8>,
    pub out_mode: Option<u8>,
    /// 설정 파일 `MidiSynth` 의 예전 값 (9.0.23 `ini_old_syn`: 0~3 그대로, 밖이면 1). `MidiOutMode` 가 없을 때 0 이면 기계 없음, 아니면 소프트웨어 음원 하나.
    /// 방식 자체(`midi_synth`)는 0·1·4·밖 = FM, 2 = SoundFont, 3 = MT-32 로 따로 정한다 (결정 2-2)
    pub old_synth: Option<u8>,
}

impl Default for MidiCfg {
    fn default() -> Self {
        Self::new()
    }
}

/// 9.0.23 `ini_long` (숫자 없으면 0)
fn long(v: &str) -> i64 {
    let t = v.trim_start();
    let (neg, d) = match t.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, t.strip_prefix('+').unwrap_or(t)),
    };
    let n = d.bytes().take_while(u8::is_ascii_digit).count();
    let x = d[..n.min(18)].parse::<i64>().unwrap_or(0);
    if neg { -x } else { x }
}

/// 예전 `MidiSynth`(이 판의 0 끔 · 1 FM · 2 SoundFont · 3 MT-32 · 4 SC-55) → 소프트웨어 기계 (9.0.23 `midi_bus_from_ui`: MT-32 면 MT-32, 아니면 GM — FM 이면 opt 1)
fn soft_dev(synth: u8) -> (u8, u8) {
    match synth {
        3 => (MDK_MT32, 0),
        4 => (MDK_GS, 0),
        2 => (MDK_GM, 0),
        _ => (MDK_GM, 1),
    }
}

impl MidiCfg {
    pub const fn new() -> Self {
        Self {
            devs: DevList::new(),
            models: [ModelRec { set: 0, c: DevCfg { kind: 0, opt: 0, rx_mask: 0xFFFF, vol: 100, pan: 0, mute: false, port: mididev::MDP_ANY } }; MODEL_MAX],
            nmodels: 0,
            jack_off: None,
            out_mode: None,
            old_synth: None,
        }
    }

    /// 키 하나를 읽는다 — 이 모음의 키였으면 `true`
    pub fn parse_key(&mut self, k: &str, v: &str) -> bool {
        match k {
            "MidiDev" => self.devs.parse_line(v),
            "MidiJackOff" => self.jack_off = Some((long(v) & 7) as u8),
            "MidiModel" => {
                // `GS기종번호,` + `MidiDev` 와 같은 줄
                let (a, rest) = v.split_once(',').unwrap_or((v, ""));
                if let Some(c) = DevCfg::parse(rest) {
                    self.put_model(ModelRec { set: (long(a) & 0xFF) as u8, c });
                }
            }
            "MidiOutMode" => {
                let x = long(v);
                self.out_mode = Some(if (0..=3).contains(&x) { x as u8 } else { 1 });
            }
            _ => return false,
        }
        true
    }

    /// 쓸 줄 모두를 `f(키, 값)` 으로 (9.0.23 `settings_flush`: `MidiOutMode` 다음 `MidiDev` 줄들)
    pub fn lines(&self, mut f: impl FnMut(&str, &str) -> Option<()>) -> Option<()> {
        if let Some(o) = self.out_mode {
            let b = [b'0' + o.min(9)];
            f("MidiOutMode", core::str::from_utf8(&b).unwrap_or("1"))?;
        }
        if self.devs.seen {
            for c in self.devs.items() {
                let mut b = [0u8; 64];
                let n = c.write(&mut b);
                f("MidiDev", core::str::from_utf8(&b[..n]).unwrap_or(""))?;
            }
        }
        if let Some(j) = self.jack_off {
            let b = [b'0' + (j & 7)];
            f("MidiJackOff", core::str::from_utf8(&b).unwrap_or("0"))?;
        }
        for m in &self.models[..self.nmodels] {
            let mut b = [0u8; 72];
            let mut n = 0;
            let mut d = m.set;
            let mut digits = [0u8; 3];
            let mut k = 0;
            loop {
                digits[k] = b'0' + d % 10;
                k += 1;
                d /= 10;
                if d == 0 {
                    break;
                }
            }
            while k > 0 {
                k -= 1;
                b[n] = digits[k];
                n += 1;
            }
            b[n] = b',';
            n += 1;
            let mut l = [0u8; 64];
            let ln = m.c.write(&mut l);
            b[n..n + ln].copy_from_slice(&l[..ln]);
            n += ln;
            f("MidiModel", core::str::from_utf8(&b[..n]).unwrap_or(""))?;
        }
        Some(())
    }

    /// 기종 기록 하나를 넣거나 바꾼다 (같은 기종이면 바꿈, 가득 차면 가장 오래된 것을 버림)
    fn put_model(&mut self, r: ModelRec) {
        let key = model_of(r.c.kind, r.c.opt, r.set);
        let at = self.models[..self.nmodels].iter().position(|m| model_of(m.c.kind, m.c.opt, m.set) == key);
        match at {
            Some(i) => self.models[i] = r,
            None if self.nmodels < MODEL_MAX => {
                self.models[self.nmodels] = r;
                self.nmodels += 1;
            }
            None => {
                self.models.rotate_left(1);
                self.models[MODEL_MAX - 1] = r;
            }
        }
    }

    /// 꽂힌 기계마다 지금 설정을 그 기종의 기록으로 (설정을 바꿀 때마다 — [`MidiCfg::store`])
    /// 같은 기종이 두 대면 방금 값이 바뀐 기계(`old` = 바로 앞 설정 줄과 다른 것)를 나중에 적어 그 값이 남게 한다
    /// (2026-12-28: 전에는 늘 뒤 기계가 이겨, 앞 기계 음량을 바꿔도 뺐다 꽂으면 뒤 기계의 옛 값이 됐음)
    fn remember(&mut self, bus: &MidiBus, sc55_set: u8, old: &DevList) {
        for pass in [false, true] {
            for (i, d) in bus.devs().iter().enumerate() {
                let c = DevCfg { kind: d.kind, opt: d.opt, rx_mask: d.rx_mask, vol: d.vol, pan: d.pan, mute: d.mute, port: d.port };
                if (old.items().get(i) != Some(&c)) != pass {
                    continue;
                }
                let (_, _, set) = model_of(d.kind, d.opt, sc55_set);
                self.put_model(ModelRec { set, c });
            }
        }
    }

    /// 기계 `d` 의 기종 기록이 있으면 받는 채널·음량·좌우·끄기·단자를 되살린다 (꽂을 때·롬으로 기종을 바꿀 때). 되살렸으면 true
    pub fn recall(&self, d: &mut MidiDev, sc55_set: u8) -> bool {
        let key = model_of(d.kind, d.opt, sc55_set);
        let Some(m) = self.models[..self.nmodels].iter().find(|m| model_of(m.c.kind, m.c.opt, m.set) == key) else {
            return false;
        };
        (d.rx_mask, d.vol, d.pan, d.mute, d.port) = (m.c.rx_mask, m.c.vol, m.c.pan, m.c.mute, m.c.port);
        true
    }

    /// 기계 `d` 의 기종 구분 (롬으로 기종이 바뀌었나 견줄 때)
    pub fn model_key(d: &MidiDev, sc55_set: u8) -> (u8, u8, u8) {
        model_of(d.kind, d.opt, sc55_set)
    }

    /// 부팅 때 단자에 기계를 꽂는다 (9.0.23 `ini_parse` 끝: `MidiDev` 줄이 있으면 그것, 없으면 예전 설정 `MidiOutMode`·`MidiSynth` 에서 기계 하나 —
    /// `MidiOutMode` 가 없으면 `MidiSynth` 0 = 없음, 그 밖 = 소프트웨어 음원)
    pub fn build(&self, synth: u8, bus: &mut MidiBus) {
        if self.devs.seen {
            bus.load_cfg(&self.devs);
            return;
        }
        bus.clear();
        // 9.0.23 ini 끝: `MidiOutMode` 가 없고 `MidiSynth` 줄이 있으면 `ini_old_syn == 0` 이면 없음, 아니면 소프트웨어 음원 (줄이 없으면 기본 소프트웨어 음원 하나)
        match self
            .out_mode
            .unwrap_or(if self.old_synth.unwrap_or(synth) == 0 {
                0
            } else {
                1
            }) {
            1 if synth != 0 => {
                let (k, o) = soft_dev(synth);
                bus.plug(k, o);
            }
            2 => {
                bus.plug(MDK_USB, 0);
            }
            3 => {
                bus.plug(MDK_FILE, 0);
            }
            _ => {}
        }
    }

    /// 지금 꽂힌 기계를 저장 줄로 (9.0.23: `MidiDev` 줄 + 예전 판이 읽을 `MidiOutMode` — `midi_ui_from_bus`)
    pub fn store(&mut self, bus: &MidiBus, sc55_set: u8) {
        let old = self.devs;
        self.devs = bus.to_cfg();
        self.remember(bus, sc55_set, &old);
        self.out_mode = Some(match bus.devs().first().map(|d| d.kind) {
            None => 0,
            Some(MDK_USB) => 2,
            Some(MDK_FILE) => 3,
            Some(_) => 1,
        });
    }

    /// 9.0.23 `midi_ui_from_bus` 의 `midi_synth` 다시 정하기: 첫 기계가 소프트웨어 음원이면 그 방식(MT-32 → 3, FM 인 GM(opt 1) → 1, 그 밖 GM·GS → 2),
    /// 기계가 없거나 첫 기계가 USB·`.mid` 녹음기면 `cur` 그대로. 틀 없는 음원(`GM_INST_SOLO`)과 저장하는 `MidiSynth` 가 이 값을 따른다.
    pub fn synth_of_first(&self, cur: u8) -> u8 {
        match self.devs.items().first() {
            Some(d) if d.kind == MDK_MT32 => 3,
            Some(d) if d.kind == MDK_GM && d.opt != 0 => 1,
            Some(d) if d.kind != MDK_USB && d.kind != MDK_FILE => 2,
            _ => cur,
        }
    }

    /// 설정 메뉴에서 예전 방식(`MidiSynth`)만 바꿨을 때 (9.0.23 `midi_bus_from_ui`): 첫 기계를 그 방식의 소프트웨어 음원으로 — 음량·좌우·끄기·채널·단자는 이어감.
    /// 0(끔) 이면 기계 없음.
    pub fn from_ui(&mut self, synth: u8) {
        let keep = self.devs.items().first().copied();
        let mut l = DevList::new();
        l.seen = true;
        if synth != 0 {
            let (kind, opt) = soft_dev(synth);
            let mut c = mididev::DevCfg {
                kind,
                opt,
                rx_mask: 0xFFFF,
                vol: 100,
                pan: 0,
                mute: false,
                port: mididev::MDP_ANY,
            };
            if let Some(k) = keep {
                c.vol = k.vol;
                c.pan = k.pan;
                c.mute = k.mute;
                c.rx_mask = if k.rx_mask != 0 { k.rx_mask } else { 0xFFFF };
                c.port = k.port;
            }
            l.push(c);
        }
        self.devs = l;
        self.out_mode = Some(if synth == 0 { 0 } else { 1 });
    }

    /// 첫 MT-32 계열 기계가 자동으로 찾을 때 먼저 볼 롬 묶음 (0 MT-32 · 1 CM-32L — 기계 설정이 CM-32L·CM-64 일 때)
    pub fn mt_model(&self) -> u8 {
        self.devs.items().iter().find(|d| d.kind == MDK_MT32).map_or(0, |d| u8::from(d.opt != 0))
    }

    /// 부팅 때 읽어야 할 롬·SoundFont — 껍데기 `fetch_midi` 의 방식 번호(2 SoundFont · 3 MT-32 · 4 SC-55 · 5 GS 기계의 SoundFont, 0 = 없음).
    /// GS 기계가 SoundFont 방식이면 GM 쪽(2)과 GS 쪽(5)을 함께 읽는다 (GS 쪽 이름이 비었거나 GM 쪽과 같으면 읽기 진행자가 5 를 건너뜀 — 9.0.23 `gs_slot`)
    pub fn rom_codes(&self, synth: u8) -> [u8; 5] {
        let mut c = [0u8; 5];
        let mut add = |k: u8, o: u8| {
            let mut put = |code: u8| c[usize::from(code - 2)] = code;
            match (k, o) {
                // 6 = CM-32P 롬: CM-64 로 고른 기계(opt 2)일 때만 읽는다 (2026-12-28 — 전에는 롬 네 개가 있으면 늘 CM-64 가 됐음).
                // 하나라도 없으면 건너뛰어 CM-32L 로 남는다
                (MDK_MT32, 2) => {
                    put(3);
                    put(6);
                }
                (MDK_MT32, _) => put(3),
                (MDK_GS, 0) => put(4),
                (MDK_GS, _) => {
                    put(2);
                    put(5);
                }
                (MDK_GM, 0) => put(2),
                _ => {}
            }
        };
        if self.devs.seen {
            for d in self.devs.items() {
                add(d.kind, d.opt);
            }
        } else if self.out_mode.unwrap_or(1) == 1 && synth != 0 {
            let (k, o) = soft_dev(synth);
            add(k, o);
        }
        c
    }
}

/// 9.0.23 `is_sf2`: 이름이 `.sf2` 로 끝나는가 (앞 세 글자는 대소문자 무시, 끝 `2` 는 그대로 — 점 앞에 한 글자 이상)
pub fn is_sf2(nm: &str) -> bool {
    let b = nm.as_bytes();
    let l = b.len();
    l > 4
        && b[l - 4] == b'.'
        && (b[l - 3] | 32) == b's'
        && (b[l - 2] | 32) == b'f'
        && b[l - 1] == b'2'
}

/// 9.0.23 `sf_is_mt32`: 이름 어디든 `mt3`·`mt-3`(대소문자 무시)이 들면 MT-32 용 SoundFont — 자동으로 고르지 않음
pub fn sf_is_mt32(nm: &str) -> bool {
    let b = nm.as_bytes();
    (0..b.len()).any(|i| {
        (b[i] | 32) == b'm'
            && b.get(i + 1).is_some_and(|&c| (c | 32) == b't')
            && (b.get(i + 2) == Some(&b'3')
                || (b.get(i + 2) == Some(&b'-') && b.get(i + 3) == Some(&b'3')))
    })
}

/// 9.0.23 `sf_load_slot` 칸 0: `SoundFont=` 이름이 없을 때 `MidiSound\SoundFont` 폴더 목록(읽힌 차례)에서 처음 나오는 `.sf2` (폴더·MT-32 용은 건너뜀)
pub fn sf_auto_pick(name: &str, is_dir: bool) -> bool {
    !is_dir && is_sf2(name) && !sf_is_mt32(name)
}

/// 9.0.23 `silence_all` 이 USB MIDI 장치로 보내는 144 바이트: 16 채널마다 서스테인 끄기(CC 64 = 0)·모든 음 끄기(CC 123)·모든 소리 끄기(CC 120)
pub fn silence_bytes() -> [u8; 16 * 9] {
    let mut b = [0u8; 16 * 9];
    for ch in 0..16u8 {
        let i = usize::from(ch) * 9;
        b[i..i + 9].copy_from_slice(&[0xB0 | ch, 0x40, 0, 0xB0 | ch, 0x7B, 0, 0xB0 | ch, 0x78, 0]);
    }
    b
}

/// 소프트웨어 음원 메모리(약 1.1 MiB)가 필요한가 — 꽂힌 소프트웨어 기계가 있을 때만 (turbo R GT 도 내장 MIDI 음원이 없어 같음)
pub fn wants_synth(bus: &MidiBus) -> bool {
    bus.devs().iter().any(|d| mididev::class(d.kind).soft)
}

/// USB MIDI 장치로 보내기 — 받아 간 바이트 수
pub type UsbSend<'a> = &'a mut dyn FnMut(&[u8]) -> usize;

/// 바깥 기계(USB MIDI 장치·`.mid` 녹음기)로의 프레임 출력 (9.0.23 `midi_frame`)
#[derive(Debug, Default)]
pub struct MidiOut {
    vel: MidiVel,
    /// `.mid` 녹음기 버퍼 (약 160 KiB — 껍데기가 따로 잡음). 없으면 녹음기 바이트는 버림
    pub rec: Option<&'static mut MidiRec>,
    /// 녹음기를 저장할 때가 됨 (가득 참·5 초 조용함) — 껍데기가 [`MidiOut::take_smf`] 로 만들어 `Audio\MIDI_####.mid` 에 쓴다
    pub flush_due: bool,
    /// USB MIDI 장치로 보낸 바이트 수
    pub usb_sent: u64,
}

impl MidiOut {
    /// 한 프레임: 첫 USB 기계의 큐 → `send`(Note On 세기 = MIDI 채널 음량 `master` × 기계 음량, 끄면 0), 첫 녹음기 기계의 큐 → 녹음기.
    /// `send` 가 없으면(USB MIDI 장치 없음) 그 바이트는 버림. `now` = ms.
    pub fn frame(&mut self, bus: &mut MidiBus, master: u8, send: Option<UsbSend<'_>>, now: u32) {
        let ui = bus.find(MDK_USB);
        let fi = bus.find(MDK_FILE);
        let mut ub = [0u8; MIDI_DEV_Q];
        let mut ut = [0u32; MIDI_DEV_Q];
        if let Some(i) = ui {
            let n = bus.take(i, &mut ub, None);
            if n > 0
                && let Some(s) = send
            {
                let d = &bus.dev[i];
                let uvol = if d.mute {
                    0
                } else {
                    i32::from(master) * i32::from(d.vol) / 100
                };
                for b in ub[..n].iter_mut() {
                    *b = self.vel.feed(*b, uvol);
                }
                self.usb_sent += s(&ub[..n]) as u64;
            }
        }
        let (b, t): (&[u8], &[u32]) = match fi {
            Some(i) => {
                let n = bus.take(i, &mut ub, Some(&mut ut));
                (&ub[..n], &ut[..n])
            }
            None => (&[], &[]),
        };
        if let Some(r) = self.rec.as_deref_mut()
            && r.frame(b, t, now)
        {
            self.flush_due = true;
        }
    }

    /// 녹음한 것을 SMF 로 `buf`(≥ `mididev::SMF_BUF`)에 만들고 비운다 — 파일 길이 (0 = 없음)
    pub fn take_smf(&mut self, buf: &mut [u8]) -> usize {
        self.flush_due = false;
        self.rec.as_deref_mut().map_or(0, |r| r.smf(buf))
    }

    /// 녹음한 것이 남아 있나 (끝낼 때 저장)
    pub fn rec_pending(&self) -> bool {
        self.rec.as_deref().is_some_and(|r| !r.is_empty())
    }
}


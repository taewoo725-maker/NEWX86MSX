// made in Kim.T.W. 수정일 : 2026-12-19
//! USB Audio Class(UAC1 1998-03-18 · UAC2 2026-09 정오표판) — 서술자 해석·클래스 요청 만들기. 계산만 한다.
//!
//! 쪽수는 `베어메탈&드라이버에관한자료\sound-strategy\usb-audio-1.0.pdf`(「UAC1 p.」), `usb-audio-2.0-2026.pdf`(「UAC2 p.」).
//! Type I 형식 서술자(UAC1 bNrChannels·bSubFrameSize·bBitResolution·표본율 목록, UAC2 bSubslotSize·bBitResolution)와
//! 형식 서술자는 USB Audio Data Formats 원문으로 확인(2026-11-28, 자료 폴더 `sound-card-drivers\usb-audio-data-formats-{1.0,2.0}.pdf`):
//! UAC1 `wFormatTag` PCM = 0x0001(FMT-1 표 A-1 p29), FORMAT_TYPE_I = 0x01(표 A-4 p30), 연속 표본율 `bSamFreqType` 0 → offset 8 아래·11 위
//! 3바이트씩, bLength 14(FMT-1 §2.2.5 표 2-1~2-3 p10~11). UAC2 Type I 은 6바이트 고정 — offset 4 `bSubslotSize`, 5 `bBitResolution`, 표본율 칸
//! 없음(클록 원천의 CS_SAM_FREQ_CONTROL)(FMT-2 §2.3.1.6 표 2-2 p15~16), `bmFormats` D0 = PCM(FMT-2 표 A-2 p29, §2.3.1.7 p16).
//!
//! 고르는 것: 재생(호스트 → 장치) 등시성 OUT 끝점이 있는 AudioStreaming 대체 설정 중 PCM Type I.
//! 48 kHz·16비트·2채널이 있으면 그것, 없으면 표본율이 가장 가까운 것 → 채널(2 > 많음 > 1) → 표본 크기(2 > 3 > 4 > 1) 순.

use crate::desc::Setup;
use crate::isoch::Pcm;

/// 오디오 인터페이스 분류(UAC1 표 A-1 p.99, UAC2 표 A-4 p.131)
pub const CLASS_AUDIO: u8 = 0x01;
/// 하위 분류(UAC1 표 A-2, UAC2 표 A-5)
pub const SUBCLASS_AUDIOCONTROL: u8 = 0x01;
pub const SUBCLASS_AUDIOSTREAMING: u8 = 0x02;
/// UAC2 인터페이스 규약(UAC2 표 A-6 p.132). UAC1 은 0.
pub const IP_VERSION_02_00: u8 = 0x20;
/// 클래스 서술자 종류(UAC1 표 A-4 p.99, UAC2 표 A-8 p.132)
pub const CS_INTERFACE: u8 = 0x24;
pub const CS_ENDPOINT: u8 = 0x25;
/// AC 서술자 하위 종류(UAC1 표 A-5 p.100, UAC2 표 A-9 p.133)
pub const AC_HEADER: u8 = 0x01;
pub const AC_INPUT_TERMINAL: u8 = 0x02;
pub const AC_OUTPUT_TERMINAL: u8 = 0x03;
pub const AC_MIXER_UNIT: u8 = 0x04;
pub const AC_SELECTOR_UNIT: u8 = 0x05;
pub const AC_FEATURE_UNIT: u8 = 0x06;
pub const AC_CLOCK_SOURCE: u8 = 0x0A;
pub const AC_CLOCK_SELECTOR: u8 = 0x0B;
pub const AC_CLOCK_MULTIPLIER: u8 = 0x0C;
/// AS 서술자 하위 종류(UAC1 표 A-6 p.100, UAC2 표 A-10 p.133)
pub const AS_GENERAL: u8 = 0x01;
pub const AS_FORMAT_TYPE: u8 = 0x02;
/// 끝점 클래스 서술자 하위 종류(UAC1 표 A-8 p.101, UAC2 표 A-13 p.134)
pub const EP_GENERAL: u8 = 0x01;
/// Type I 형식(UAC1 표 B-10 p.111 의 bFormatType)
pub const FORMAT_TYPE_I: u8 = 0x01;
/// UAC1 wFormatTag PCM(UAC1 표 B-9 p.111)
pub const WFORMAT_PCM: u16 = 0x0001;
/// 단자 종류: USB 스트리밍(UAC1 표 B-6 p.109). 0x03xx = 출력 단자(스피커 0x0301 등, 단자 종류 문서 — 자료 폴더에 없음)
pub const TT_USB_STREAMING: u16 = 0x0101;
/// 요청 코드: UAC1 SET_CUR 0x01·GET_CUR 0x81(표 A-9 p.101), UAC2 CUR 0x01·RANGE 0x02(표 A-14 p.134)
pub const REQ_SET_CUR: u8 = 0x01;
pub const REQ_GET_CUR: u8 = 0x81;
pub const REQ2_CUR: u8 = 0x01;
pub const REQ2_RANGE: u8 = 0x02;
/// 컨트롤 선택자: UAC1 SAMPLING_FREQ_CONTROL(끝점, 표 A-19 p.104), UAC2 CS_SAM_FREQ_CONTROL(표 A-17 p.135)·
/// CX_CLOCK_SELECTOR_CONTROL(표 A-18 p.136), 음 끄기 MUTE_CONTROL·FU_MUTE_CONTROL(UAC1 표 A-11 p.102, UAC2 표 A-23 p.137)
pub const SAMPLING_FREQ_CONTROL: u8 = 0x01;
pub const CS_SAM_FREQ_CONTROL: u8 = 0x01;
pub const CX_CLOCK_SELECTOR_CONTROL: u8 = 0x01;
pub const MUTE_CONTROL: u8 = 0x01;
/// 소리 크기 VOLUME_CONTROL·FU_VOLUME_CONTROL(UAC1 표 A-11 p.102, UAC2 표 A-23 p.137). 값은 i16, 1/256 dB 단위(UAC1 §5.2.2.4.3.2 p.77)
pub const VOLUME_CONTROL: u8 = 0x02;
/// UAC1 GET_MIN·GET_MAX·GET_RES(표 A-9 p.101)
pub const REQ_GET_MIN: u8 = 0x82;
pub const REQ_GET_MAX: u8 = 0x83;
pub const REQ_GET_RES: u8 = 0x84;

/// 규격 판.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    V1,
    V2,
}

/// 지원 표본율: 낱값 목록(최대 8개) 또는 연속 범위.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rates {
    pub list: [u32; 8],
    pub n: u8,
    /// 연속 범위(아래, 위) — 둘 다 0 이면 없음
    pub lo: u32,
    pub hi: u32,
}

impl Rates {
    pub fn push(&mut self, r: u32) {
        if usize::from(self.n) < self.list.len() && r != 0 && !self.list[..usize::from(self.n)].contains(&r) {
            self.list[usize::from(self.n)] = r;
            self.n += 1;
        }
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0 && self.hi == 0
    }

    /// `want` 에 가장 가까운 지원 표본율.
    pub fn nearest(&self, want: u32) -> Option<u32> {
        let mut best: Option<u32> = None;
        let mut consider = |r: u32| {
            if best.is_none_or(|b| r.abs_diff(want) < b.abs_diff(want)) {
                best = Some(r);
            }
        };
        for &r in &self.list[..usize::from(self.n)] {
            consider(r);
        }
        if self.hi != 0 {
            // 깨진 서술자·장치 응답으로 lo > hi 가 와도 패닉하지 않게 (clamp 는 min > max 에서 패닉)
            consider(want.clamp(self.lo.min(self.hi), self.lo.max(self.hi)));
        }
        best
    }
}

/// 피드백 끝점(비동기 받는 쪽의 등시성 IN, UAC1 §3.7.2.2 p.32 · UAC2 §4.10.2 p.87).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FbEp {
    pub addr: u8,
    pub max_packet: u16,
    pub interval: u8,
    /// UAC1 bRefresh(2^값 ms 마다 새 값), UAC2 는 0
    pub refresh: u8,
}

/// 재생에 쓸 수 있는 AudioStreaming 대체 설정 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OutAlt {
    pub iface: u8,
    pub alt: u8,
    /// 등시성 OUT 끝점 주소
    pub ep: u8,
    /// 패킷 최대 바이트(wMaxPacketSize 비트 10..0)
    pub max_packet: u16,
    /// 버스트 수 − 1 (고속 wMaxPacketSize 비트 12..11, 초고속 동반 서술자 bMaxBurst)
    pub burst: u8,
    /// 초고속 Mult(동반 서술자 bmAttributes 비트 1..0)
    pub mult: u8,
    pub interval: u8,
    /// 동기 방식(bmAttributes 비트 3..2: 1 비동기, 2 적응, 3 동기 — UAC1 p.61)
    pub sync: u8,
    pub fb: Option<FbEp>,
    /// 이 인터페이스가 이어진 단자(bTerminalLink)
    pub terminal: u8,
    pub channels: u8,
    pub subslot: u8,
    pub bits: u8,
    /// UAC1: 서술자의 표본율. UAC2: 비어 있음(클록 RANGE 요청으로 안다)
    pub rates: Rates,
    /// UAC1 EP_GENERAL bmAttributes D0 — 끝점 SET_CUR(표본율)를 받는다(UAC1 표 4-21 p.62)
    pub sr_control: bool,
    /// D7 MaxPacketsOnly — 짧은 패킷을 최대 크기로 채워야 함
    pub max_packets_only: bool,
    pcm: bool,
}

/// AudioControl 안의 개체(단자·단위·클록) 하나 — 경로를 따라가는 데 필요한 것만.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Entity {
    pub id: u8,
    pub subtype: u8,
    /// 단자 종류(단자만)
    pub ty: u16,
    /// 입력 하나(출력 단자·기능 단위·클록 곱하기) 또는 첫 입력(믹서·선택)
    pub source: u8,
    /// UAC2 단자의 클록(bCSourceID)
    pub clock: u8,
    /// 기능 단위: 음 끄기를 쓸 수 있는 채널 비트(0 = 마스터, 1·2 = 왼쪽·오른쪽). 클록 원천: bmAttributes | bmControls << 8
    pub bits: u16,
    /// 기능 단위: 소리 크기를 쓸 수 있는 채널 비트(0 = 마스터, 1·2 = 왼쪽·오른쪽)
    pub vol_bits: u16,
    /// 클록 선택기 입력(최대 4)
    pub inputs: [u8; 4],
    pub n_inputs: u8,
}

/// 설정 서술자 안의 오디오 기능 하나.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioFn {
    pub version: Version,
    pub config_value: u8,
    pub ac_iface: u8,
    pub alts: [OutAlt; 8],
    pub n_alts: u8,
    pub ents: [Entity; 24],
    pub n_ents: u8,
    /// 재생 아닌(녹음 IN 등) 또는 PCM Type I 가 아닌 대체 설정 수 — 시험판 로그의 "unsupported" 근거
    pub skipped: u8,
}

/// [`AudioFn::choose`] 결과.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// `alts` 안의 순번
    pub index: usize,
    /// 쓸 표본율
    pub rate: u32,
    /// 48 kHz·16비트·2채널 그대로인가(아니면 변환 — 그 비율을 시험판 로그에)
    pub exact: bool,
}

impl AudioFn {
    pub fn alt(&self, c: &Choice) -> &OutAlt {
        &self.alts[c.index]
    }

    pub fn entity(&self, id: u8) -> Option<&Entity> {
        self.ents[..usize::from(self.n_ents)].iter().find(|e| e.id == id && id != 0)
    }

    /// 대체 설정을 고른다. `clock_rates` = UAC2 클록 RANGE 로 안 표본율(UAC1 은 `None` — 서술자 값을 씀).
    pub fn choose(&self, clock_rates: Option<&Rates>) -> Option<Choice> {
        let mut best: Option<(Choice, (u32, u8, u8))> = None;
        for (i, a) in self.alts[..usize::from(self.n_alts)].iter().enumerate() {
            let rates = clock_rates.filter(|r| !r.is_empty()).unwrap_or(&a.rates);
            // 표본율을 모르면(UAC2 인데 RANGE 를 못 읽음) 48 kHz 를 바라고 시도한다
            let rate = if rates.is_empty() { 48_000 } else { rates.nearest(48_000)? };
            let ch = match a.channels {
                2 => 0,
                1 => 2,
                _ => 1,
            };
            let sz = match a.subslot {
                2 => 0,
                3 => 1,
                4 => 2,
                _ => 3,
            };
            let cost = (rate.abs_diff(48_000), ch, sz);
            if best.is_none_or(|(_, c)| cost < c) {
                best = Some((Choice { index: i, rate, exact: cost == (0, 0, 0) && a.bits == 16 }, cost));
            }
        }
        best.map(|(c, _)| c)
    }

    /// 고른 대체 설정의 PCM 형식.
    pub fn pcm(&self, c: &Choice) -> Pcm {
        let a = self.alt(c);
        Pcm { rate: c.rate, channels: a.channels, subslot: a.subslot, bits: a.bits }
    }

    /// UAC2: 단자 `terminal` 의 클록 원천과(있으면) 지나는 클록 선택기 (선택기 번호, 고를 입력 핀 1).
    /// 선택기는 첫 입력, 곱하기는 그 입력을 따라간다(최대 4단).
    pub fn clock_path(&self, terminal: u8) -> Option<(u8, Option<(u8, u8)>)> {
        let mut id = self.entity(terminal)?.clock;
        let mut sel = None;
        for _ in 0..4 {
            let e = self.entity(id)?;
            match e.subtype {
                AC_CLOCK_SOURCE => return Some((id, sel)),
                AC_CLOCK_SELECTOR if e.n_inputs > 0 => {
                    if sel.is_none() {
                        sel = Some((id, 1));
                    }
                    id = e.inputs[0];
                }
                AC_CLOCK_MULTIPLIER => id = e.source,
                _ => return None,
            }
        }
        None
    }

    /// UAC2 클록 원천의 표본율 컨트롤을 호스트가 바꿀 수 있는가(bmControls D1..0 = 0b11, UAC2 표 4-6 p.49).
    pub fn clock_programmable(&self, clock: u8) -> bool {
        self.entity(clock).is_some_and(|e| (e.bits >> 8) & 3 == 3)
    }

    /// 재생 경로(스트리밍 단자 `terminal` → … → 출력 단자)에 있는 음 끄기 가능한 기능 단위 (단위 번호, 채널 비트).
    /// 출력 단자에서 거꾸로 입력을 따라가(최대 8단) `terminal` 에 닿는 경로의 첫 기능 단위.
    pub fn mute_unit(&self, terminal: u8) -> Option<(u8, u16)> {
        for ot in self.ents[..usize::from(self.n_ents)].iter().filter(|e| e.subtype == AC_OUTPUT_TERMINAL && e.ty != TT_USB_STREAMING) {
            let mut id = ot.source;
            let mut fu = None;
            for _ in 0..8 {
                if id == terminal {
                    if fu.is_some() {
                        return fu;
                    }
                    break;
                }
                let Some(e) = self.entity(id) else { break };
                if e.subtype == AC_FEATURE_UNIT && e.bits != 0 && fu.is_none() {
                    fu = Some((e.id, e.bits));
                }
                id = e.source;
            }
        }
        None
    }

    /// 재생 경로에 있는 소리 크기를 바꿀 수 있는 첫 기능 단위 (단위 번호, 채널 비트). 찾는 길은 [`Self::mute_unit`] 와 같다.
    pub fn volume_unit(&self, terminal: u8) -> Option<(u8, u16)> {
        for ot in self.ents[..usize::from(self.n_ents)].iter().filter(|e| e.subtype == AC_OUTPUT_TERMINAL && e.ty != TT_USB_STREAMING) {
            let mut id = ot.source;
            let mut fu = None;
            for _ in 0..8 {
                if id == terminal {
                    if fu.is_some() {
                        return fu;
                    }
                    break;
                }
                let Some(e) = self.entity(id) else { break };
                if e.subtype == AC_FEATURE_UNIT && e.vol_bits != 0 && fu.is_none() {
                    fu = Some((e.id, e.vol_bits));
                }
                id = e.source;
            }
        }
        None
    }

    /// 재생 대체 설정 (`iface`, `alt`) 의 스트리밍 단자 — 블록 계획으로 켠 장치도 전체 서술자에서 기능 단위를 찾을 수 있게
    pub fn terminal_of(&self, iface: u8, alt: u8) -> Option<u8> {
        self.alts[..usize::from(self.n_alts)].iter().find(|a| a.iface == iface && a.alt == alt).map(|a| a.terminal)
    }
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn le24(b: &[u8], i: usize) -> u32 {
    u32::from(b[i]) | (u32::from(b[i + 1]) << 8) | (u32::from(b[i + 2]) << 16)
}

fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

/// 설정 서술자 전체에서 첫 오디오 기능(AudioControl + 재생 AudioStreaming)을 찾는다. 재생 대체 설정이 하나도 없으면 `None`.
pub fn find_audio(cfg: &[u8]) -> Option<AudioFn> {
    let f = parse(cfg)?;
    (f.n_alts > 0).then_some(f)
}

/// [`find_audio`] 와 같되 재생 설정이 없어도 AudioControl 이 있으면 돌려준다(지원 불가 장치 기록용).
pub fn parse(cfg: &[u8]) -> Option<AudioFn> {
    if cfg.len() < 9 || cfg[1] != 2 {
        return None;
    }
    let mut f = AudioFn {
        version: Version::V1,
        config_value: cfg[5],
        ac_iface: 0,
        alts: [OutAlt::default(); 8],
        n_alts: 0,
        ents: [Entity::default(); 24],
        n_ents: 0,
        skipped: 0,
    };
    let mut have_ac = false;
    // 지금 보고 있는 인터페이스: 0 = 관계없음, 1 = AC, 2 = AS(대체 설정 > 0)
    let mut cur = 0u8;
    let mut a = OutAlt::default();
    let mut a_ok = false; // `a` 에 재생 끝점이 있음
    let mut last_ep_out = false; // 마지막 끝점이 `a` 의 데이터 끝점(동반 서술자를 붙이려고)
    let flush = |f: &mut AudioFn, a: &OutAlt, ok: bool| {
        if ok && a.pcm && a.channels > 0 && a.subslot > 0 {
            if usize::from(f.n_alts) < f.alts.len() {
                f.alts[usize::from(f.n_alts)] = *a;
                f.n_alts += 1;
            }
        } else {
            f.skipped = f.skipped.saturating_add(1);
        }
    };
    let mut i = 0usize;
    while i + 2 <= cfg.len() {
        let len = usize::from(cfg[i]);
        if len < 2 || i + len > cfg.len() {
            break;
        }
        let d = &cfg[i..i + len];
        i += len;
        match d[1] {
            4 if len >= 9 => {
                if cur == 2 {
                    flush(&mut f, &a, a_ok);
                }
                cur = 0;
                a_ok = false;
                last_ep_out = false;
                let (num, alt, class, sub, proto) = (d[2], d[3], d[5], d[6], d[7]);
                if class != CLASS_AUDIO {
                    continue;
                }
                if sub == SUBCLASS_AUDIOCONTROL {
                    if have_ac {
                        // 둘째 오디오 기능은 보지 않는다 — 첫 기능에 재생이 없으면 그것을 대신 쓴다
                        if f.n_alts > 0 {
                            break;
                        }
                        f.n_ents = 0;
                    }
                    have_ac = true;
                    f.ac_iface = num;
                    f.version = if proto == IP_VERSION_02_00 { Version::V2 } else { Version::V1 };
                    cur = 1;
                } else if sub == SUBCLASS_AUDIOSTREAMING && have_ac && alt != 0 {
                    cur = 2;
                    a = OutAlt { iface: num, alt, ..OutAlt::default() };
                }
            }
            CS_INTERFACE if cur == 1 && len >= 4 => {
                let mut e = Entity { id: d[3], subtype: d[2], ..Entity::default() };
                let v2 = f.version == Version::V2;
                match d[2] {
                    AC_INPUT_TERMINAL if len >= 8 => {
                        e.ty = le16(d, 4);
                        if v2 {
                            e.clock = d[7];
                        }
                    }
                    AC_OUTPUT_TERMINAL if len >= 9 => {
                        e.ty = le16(d, 4);
                        e.source = d[7];
                        if v2 {
                            e.clock = d[8];
                        }
                    }
                    AC_FEATURE_UNIT if !v2 && len >= 7 => {
                        // UAC1 표 4-7 p.43: bSourceID 4, bControlSize 5, bmaControls(0..) 6 부터 n 바이트씩, D0 = 음 끄기
                        e.source = d[4];
                        let n = usize::from(d[5]);
                        if n > 0 {
                            for ch in 0..3usize {
                                let o = 6 + ch * n;
                                if o < len - 1 && d[o] & 1 != 0 {
                                    e.bits |= 1 << ch;
                                }
                                // D1 = 소리 크기
                                if o < len - 1 && d[o] & 2 != 0 {
                                    e.vol_bits |= 1 << ch;
                                }
                            }
                        }
                    }
                    AC_FEATURE_UNIT if v2 && len >= 10 => {
                        // UAC2 표 4-13 p.59: bSourceID 4, bmaControls(0..) 5 부터 4 바이트씩, D1..0 = 음 끄기(0b11 = 호스트가 바꿈)
                        e.source = d[4];
                        for ch in 0..3usize {
                            let o = 5 + ch * 4;
                            if o + 4 < len && le32(d, o) & 3 == 3 {
                                e.bits |= 1 << ch;
                            }
                            // D3..2 = 소리 크기(0b11 = 호스트가 바꿈)
                            if o + 4 < len && (le32(d, o) >> 2) & 3 == 3 {
                                e.vol_bits |= 1 << ch;
                            }
                        }
                    }
                    AC_MIXER_UNIT | AC_SELECTOR_UNIT if len >= 6 => {
                        // 입력 수 4, 첫 입력 5 (UAC1 표 4-5·4-6, UAC2 표 4-11·4-12 — 둘 다 같은 자리)
                        if d[4] > 0 {
                            e.source = d[5];
                        }
                    }
                    AC_CLOCK_SOURCE if len >= 8 => {
                        // UAC2 표 4-6 p.49: bmAttributes 4, bmControls 5
                        e.bits = u16::from(d[4]) | (u16::from(d[5]) << 8);
                    }
                    AC_CLOCK_SELECTOR if len >= 6 => {
                        // UAC2 표 4-7 p.50: bNrInPins 4, baCSourceID 5..
                        let p = usize::from(d[4]).min(4).min(len - 5);
                        e.inputs[..p].copy_from_slice(&d[5..5 + p]);
                        e.n_inputs = p as u8;
                    }
                    AC_CLOCK_MULTIPLIER if len >= 5 => e.source = d[4],
                    _ => {}
                }
                if d[2] != AC_HEADER && usize::from(f.n_ents) < f.ents.len() {
                    f.ents[usize::from(f.n_ents)] = e;
                    f.n_ents += 1;
                }
            }
            CS_INTERFACE if cur == 2 && len >= 3 => match d[2] {
                AS_GENERAL if f.version == Version::V1 && len >= 7 => {
                    // UAC1 표 4-19 p.60: bTerminalLink 3, bDelay 4, wFormatTag 5
                    a.terminal = d[3];
                    a.pcm = le16(d, 5) == WFORMAT_PCM;
                }
                AS_GENERAL if f.version == Version::V2 && len >= 11 => {
                    // UAC2 표 4-27 p.76: bTerminalLink 3, bmControls 4, bFormatType 5, bmFormats 6..10, bNrChannels 10
                    a.terminal = d[3];
                    a.pcm = d[5] == FORMAT_TYPE_I && le32(d, 6) & 1 != 0;
                    a.channels = d[10];
                }
                AS_FORMAT_TYPE if len >= 4 && d[3] == FORMAT_TYPE_I => {
                    if f.version == Version::V1 && len >= 8 {
                        // UAC1 표 B-10 p.111: bNrChannels 4, bSubFrameSize 5, bBitResolution 6, bSamFreqType 7, tSamFreq 8.. (3바이트씩)
                        a.channels = d[4];
                        a.subslot = d[5];
                        a.bits = d[6];
                        let nf = usize::from(d[7]);
                        if nf == 0 && len >= 14 {
                            a.rates.lo = le24(d, 8);
                            a.rates.hi = le24(d, 11);
                        }
                        for k in 0..nf {
                            let o = 8 + 3 * k;
                            if o + 3 <= len {
                                a.rates.push(le24(d, o));
                            }
                        }
                    } else if f.version == Version::V2 && len >= 6 {
                        a.subslot = d[4];
                        a.bits = d[5];
                    }
                }
                _ => {}
            },
            5 if cur == 2 && len >= 7 => {
                // 표준 끝점(UAC1 표 4-20 p.61, UAC2 표 4-33·4-35 p.86~87)
                let (addr, attr, mps, ival) = (d[2], d[3], le16(d, 4), d[6]);
                last_ep_out = false;
                if attr & 3 != 1 {
                    continue; // 등시성이 아님
                }
                let usage = (attr >> 4) & 3;
                if addr & 0x80 == 0 && usage != 1 && a.ep == 0 {
                    a.ep = addr;
                    a.max_packet = mps & 0x7ff;
                    a.burst = ((mps >> 11) & 3) as u8;
                    a.interval = ival;
                    a.sync = (attr >> 2) & 3;
                    a_ok = true;
                    last_ep_out = true;
                    if len >= 9 && d[8] != 0 {
                        a.fb = Some(FbEp { addr: d[8], ..FbEp::default() });
                    }
                } else if addr & 0x80 != 0 && (usage == 1 || a.fb.is_some_and(|fb| fb.addr == addr)) {
                    // 피드백 끝점: UAC2 는 사용 종류 01, UAC1 은 데이터 끝점의 bSynchAddress 가 가리키는 IN 끝점
                    a.fb = Some(FbEp { addr, max_packet: mps & 0x7ff, interval: ival, refresh: if len >= 8 { d[7] } else { 0 } });
                }
            }
            CS_ENDPOINT if cur == 2 && len >= 4 && d[2] == EP_GENERAL && last_ep_out => {
                // UAC1 표 4-21 p.62: bmAttributes 3 (D0 표본율, D7 MaxPacketsOnly). UAC2 표 4-34 p.87 도 bmAttributes D7 이 같다.
                a.sr_control = f.version == Version::V1 && d[3] & 1 != 0;
                a.max_packets_only = d[3] & 0x80 != 0;
            }
            0x30 if cur == 2 && len >= 6 && last_ep_out => {
                // USB3 끝점 동반: bMaxBurst 2, bmAttributes 3 (등시성 Mult = 비트 1..0)
                a.burst = d[2];
                a.mult = d[3] & 3;
            }
            _ => {}
        }
    }
    if cur == 2 {
        flush(&mut f, &a, a_ok);
    }
    // bSynchAddress 만 있고 그 끝점 서술자를 못 찾은 피드백은 버린다(최대 패킷을 모름)
    for alt in f.alts[..usize::from(f.n_alts)].iter_mut() {
        if alt.fb.is_some_and(|fb| fb.max_packet == 0) {
            alt.fb = None;
        }
    }
    have_ac.then_some(f)
}

fn setup(req_type: u8, req: u8, value: u16, index: u16, len: u16) -> Setup {
    let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), len.to_le_bytes());
    [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]]
}

/// UAC1 끝점 표본율 쓰기: bmRequestType 00100010B, SET_CUR, wValue = SAMPLING_FREQ_CONTROL << 8, wIndex = 끝점, 3바이트
/// (UAC1 표 5-56 p.95 · 표 5-58 p.96). 데이터는 [`rate3`].
pub fn uac1_set_rate(ep: u8) -> Setup {
    setup(0x22, REQ_SET_CUR, u16::from(SAMPLING_FREQ_CONTROL) << 8, u16::from(ep), 3)
}

/// UAC1 끝점 표본율 읽기(표 5-57 p.95).
pub fn uac1_get_rate(ep: u8) -> Setup {
    setup(0xA2, REQ_GET_CUR, u16::from(SAMPLING_FREQ_CONTROL) << 8, u16::from(ep), 3)
}

/// 표본율 3바이트(tSampleFreq, Hz).
pub fn rate3(rate: u32) -> [u8; 3] {
    let b = rate.to_le_bytes();
    [b[0], b[1], b[2]]
}

/// UAC2 요청(UAC2 표 5-1 p.90): 인터페이스 대상, wValue = CS << 8 | CN, wIndex = 개체 << 8 | 인터페이스.
fn req2(get: bool, req: u8, cs: u8, cn: u8, entity: u8, iface: u8, len: u16) -> Setup {
    setup(if get { 0xA1 } else { 0x21 }, req, (u16::from(cs) << 8) | u16::from(cn), (u16::from(entity) << 8) | u16::from(iface), len)
}

/// UAC2 클록 원천 표본율 쓰기(CUR, 4바이트 dCUR — UAC2 §5.2.5.1.1 p.97, 표 5-6 p.93).
pub fn uac2_set_clock(clock: u8, ac_iface: u8) -> Setup {
    req2(false, REQ2_CUR, CS_SAM_FREQ_CONTROL, 0, clock, ac_iface, 4)
}

/// UAC2 클록 원천 표본율 읽기(CUR).
pub fn uac2_get_clock(clock: u8, ac_iface: u8) -> Setup {
    req2(true, REQ2_CUR, CS_SAM_FREQ_CONTROL, 0, clock, ac_iface, 4)
}

/// UAC2 클록 원천 표본율 범위 읽기(RANGE: wNumSubRanges + (dMIN, dMAX, dRES) × n — 표 5-7 p.93). `len` 바이트까지.
pub fn uac2_get_range(clock: u8, ac_iface: u8, len: u16) -> Setup {
    req2(true, REQ2_RANGE, CS_SAM_FREQ_CONTROL, 0, clock, ac_iface, len)
}

/// UAC2 클록 선택기 입력 고르기(CUR, 1바이트 핀 번호 — 표 A-18 p.136).
pub fn uac2_set_selector(id: u8, ac_iface: u8) -> Setup {
    req2(false, REQ2_CUR, CX_CLOCK_SELECTOR_CONTROL, 0, id, ac_iface, 1)
}

/// 기능 단위 음 끄기(채널 `ch`, 0 = 마스터): UAC1 SET_CUR MUTE_CONTROL(표 5-26 p.80 근처 배치는 UAC2 표 5-1 과 같음), UAC2 CUR FU_MUTE_CONTROL.
/// 둘 다 bmRequestType 0x21, bRequest 0x01, 1바이트(1 = 끔).
pub fn set_mute(unit: u8, ch: u8, ac_iface: u8) -> Setup {
    req2(false, REQ_SET_CUR, MUTE_CONTROL, ch, unit, ac_iface, 1)
}

/// 기능 단위 소리 크기 요청(채널 `ch`, 0 = 마스터, 2바이트 i16 1/256 dB): UAC1 SET_CUR·GET_MIN·GET_MAX·GET_RES 는 `req` 그대로
/// (bmRequestType 0x21 쓰기·0xA1 읽기 — UAC1 §5.2.2.4.1 p.75), UAC2 CUR 쓰기는 `REQ2_CUR`.
pub fn volume(req: u8, unit: u8, ch: u8, ac_iface: u8) -> Setup {
    req2(req & 0x80 != 0, req, VOLUME_CONTROL, ch, unit, ac_iface, 2)
}

/// UAC2 소리 크기 범위 읽기(RANGE: wNumSubRanges(2) + (wMIN, wMAX, wRES) 2바이트씩 — UAC2 §5.2.5.7.2 p.105, 표 5-9 p.94의 2바이트 판).
/// 첫 범위만 쓰므로 8바이트.
pub fn uac2_volume_range(unit: u8, ch: u8, ac_iface: u8) -> Setup {
    req2(true, REQ2_RANGE, VOLUME_CONTROL, ch, unit, ac_iface, 8)
}

/// 시작할 때 소리 크기·음 끄기를 장치에 넣을 자리 (전체 서술자에서 — 블록 계획으로 켠 장치도 같이 씀)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Level {
    pub v2: bool,
    pub ac_iface: u8,
    /// 음 끄기 기능 단위 (번호, 채널 비트)
    pub mute: Option<(u8, u16)>,
    /// 소리 크기 기능 단위 (번호, 채널 비트)
    pub vol: Option<(u8, u16)>,
}

impl Level {
    /// 스트리밍 단자 `terminal` 의 재생 경로에서 찾는다
    pub fn find(f: &AudioFn, terminal: u8) -> Self {
        Self { v2: f.version == Version::V2, ac_iface: f.ac_iface, mute: f.mute_unit(terminal), vol: f.volume_unit(terminal) }
    }
}

/// 채널 하나의 소리 크기 결과 (시험판 로그 한 줄)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VolCh {
    pub unit: u8,
    pub ch: u8,
    pub min: i16,
    pub max: i16,
    pub res: i16,
    /// 넣은 값 (1/256 dB)
    pub set: i16,
    /// 범위를 읽었나 · 넣기가 받아들여졌나
    pub range_ok: bool,
    pub ok: bool,
}

/// [`apply_level`] 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LevelReport {
    /// 음 끄기 단위가 있었나 · 풀기가 하나라도 받아들여졌나
    pub mute_unit: Option<u8>,
    pub unmute_ok: bool,
    /// 채널마다 (0 = 마스터, 1·2 = 왼쪽·오른쪽)
    pub vol: [Option<VolCh>; 3],
}

/// 넣을 소리 크기: 0 dB 를 `[min, max]` 로 자르고, 걸음(`res`)이 있으면 `min` 에서 걸음 위의 값으로 (0 dB 아래로 내림 — 갑자기 커지지 않게).
/// UAC1 0x8000 은 "−∞ dB"(CUR 전용)라 범위 끝으로 오면 하나 위로 본다.
pub fn volume_target(min: i16, max: i16, res: i16) -> i16 {
    let lo = i32::from(min.max(i16::MIN + 1));
    let hi = i32::from(max).max(lo);
    let mut v = 0i32.clamp(lo, hi);
    let r = i32::from(res);
    if r > 0 && v > lo {
        v = lo + (v - lo) / r * r;
    }
    v as i16
}

fn i16_at(b: &[u8], i: usize) -> i16 {
    i16::from_le_bytes([b[i], b[i + 1]])
}

/// 시작할 때(대체 설정을 고른 뒤): 기능 단위의 음 끄기를 풀고(SET_CUR 0) 소리 크기를 0 dB 로(범위 안으로 자름). 값싼 UAC1 장치는
/// 켜질 때 가장 작은 소리이거나 음이 꺼진 채라 이것 없이는 소리가 안 난다(2026-12-19 AB13X 0020:0B21). 범위를 못 읽는 채널은 건너뛴다.
/// 실패해도 재생은 계속(돌려주는 값은 시험판 로그용).
pub fn apply_level<C: Control>(l: &Level, c: &mut C) -> LevelReport {
    let mut r = LevelReport::default();
    if let Some((unit, bits)) = l.mute {
        r.mute_unit = Some(unit);
        for ch in 0..3u8 {
            if bits & (1 << ch) != 0 {
                r.unmute_ok |= c.out(set_mute(unit, ch, l.ac_iface), &[0]).is_ok();
            }
        }
    }
    let Some((unit, bits)) = l.vol else { return r };
    for ch in 0..3u8 {
        if bits & (1 << ch) == 0 {
            continue;
        }
        let mut v = VolCh { unit, ch, ..VolCh::default() };
        let range = if l.v2 {
            let mut b = [0u8; 8];
            c.inp(uac2_volume_range(unit, ch, l.ac_iface), &mut b).ok().filter(|_| u16::from_le_bytes([b[0], b[1]]) >= 1).map(|_| (i16_at(&b, 2), i16_at(&b, 4), i16_at(&b, 6)))
        } else {
            let mut get = |req: u8| {
                let mut b = [0u8; 2];
                c.inp(volume(req, unit, ch, l.ac_iface), &mut b).ok().map(|_| i16_at(&b, 0))
            };
            match (get(REQ_GET_MIN), get(REQ_GET_MAX)) {
                (Some(mn), Some(mx)) => Some((mn, mx, get(REQ_GET_RES).unwrap_or(1))),
                _ => None,
            }
        };
        if let Some((mn, mx, rs)) = range {
            (v.min, v.max, v.res, v.range_ok) = (mn, mx, rs, true);
            v.set = volume_target(mn, mx, rs);
            let set_req = if l.v2 { REQ2_CUR } else { REQ_SET_CUR };
            v.ok = c.out(volume(set_req, unit, ch, l.ac_iface), &v.set.to_le_bytes()).is_ok();
        }
        r.vol[usize::from(ch)] = Some(v);
    }
    r
}

/// UAC2 RANGE 응답 → 표본율. dMIN == dMAX 인 것은 낱값, 아니면 연속(가장 넓은 범위 하나).
pub fn parse_range(b: &[u8]) -> Rates {
    let mut r = Rates::default();
    if b.len() < 2 {
        return r;
    }
    let n = usize::from(le16(b, 0));
    for k in 0..n {
        let o = 2 + 12 * k;
        if o + 12 > b.len() {
            break;
        }
        let (lo, hi, res) = (le32(b, o), le32(b, o + 4), le32(b, o + 8));
        if lo == hi {
            r.push(lo);
        } else if hi > lo {
            // 걸음(dRES)이 있는 범위는 걸음 위의 값만 되지만, 48 kHz 가 걸음 위에 있으면 그것을 낱값으로도 넣어 둔다
            if res > 0 && (48_000u32.wrapping_sub(lo)).is_multiple_of(res) && (lo..=hi).contains(&48_000) {
                r.push(48_000);
            }
            if hi - lo > r.hi.saturating_sub(r.lo) {
                r.lo = lo;
                r.hi = hi;
            }
        }
    }
    r
}

/// 제어 전송(EP0) — 실제로는 io-usb 의 장치, 시험에서는 가짜 장치. `Err` = 완료 코드(STALL 6 등, 시간 초과는 0xFF).
pub trait Control {
    fn out(&mut self, setup: Setup, data: &[u8]) -> Result<(), u8>;
    /// `buf.len()` 바이트를 읽는다
    fn inp(&mut self, setup: Setup, buf: &mut [u8]) -> Result<(), u8>;
}

/// 붙일 때 정한 것(대체 설정·클록·음 끄기 단위).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    pub choice: Choice,
    /// UAC2 클록 원천
    pub clock: Option<u8>,
    /// UAC2 클록 선택기(번호, 핀)
    pub selector: Option<(u8, u8)>,
    /// 음 끄기 기능 단위(번호, 채널 비트) — 없으면 소프트웨어로 0 을 보낸다
    pub mute: Option<(u8, u16)>,
    /// UAC2 클록이 알려 준 표본율(UAC1 은 비어 있음)
    pub clock_rates: Rates,
}

/// 협상: UAC2 면 클록 RANGE 를 읽고(먼저 2바이트로 개수, 그다음 전체 — 최대 8 범위), 대체 설정을 고르고, 음 끄기 단위를 찾는다.
/// 고를 것이 없으면 `None`(지원 불가).
pub fn plan<C: Control>(f: &AudioFn, c: &mut C) -> Option<Plan> {
    let mut clock = None;
    let mut selector = None;
    let mut rates = Rates::default();
    if f.version == Version::V2
        && f.n_alts > 0
        && let Some((clk, sel)) = f.clock_path(f.alts[0].terminal)
    {
        clock = Some(clk);
        selector = sel;
        let mut n = [0u8; 2];
        if c.inp(uac2_get_range(clk, f.ac_iface, 2), &mut n).is_ok() {
            let cnt = usize::from(u16::from_le_bytes(n)).clamp(1, 8);
            let mut b = [0u8; 2 + 12 * 8];
            let len = 2 + 12 * cnt;
            if c.inp(uac2_get_range(clk, f.ac_iface, len as u16), &mut b[..len]).is_ok() {
                rates = parse_range(&b[..len]);
            }
        }
    }
    let choice = f.choose(Some(&rates))?;
    Some(Plan { choice, clock, selector, mute: f.mute_unit(f.alt(&choice).terminal), clock_rates: rates })
}

/// 스트림 시작 직전의 장치 준비. 순서:
/// UAC2 — 클록 선택기 핀 → 클록 표본율 CUR(바꿀 수 있는 클록만) → 읽어 확인 → SET_INTERFACE(대체 설정).
/// UAC1 — SET_INTERFACE → 끝점 표본율 SET_CUR(EP_GENERAL D0 가 있을 때만) → GET_CUR 로 확인
/// (UAC1 끝점 요청은 그 끝점이 있는 대체 설정을 고른 뒤라야 뜻이 있다).
/// 표본율 요청의 STALL 은 무시한다(고정 표본율 장치). SET_INTERFACE 가 실패하면 `Err`. 돌려주는 값 = 장치가 실제로 쓰는 표본율
/// (읽어 보지 못했거나 엉뚱하면 고른 값).
pub fn start<C: Control>(f: &AudioFn, p: &Plan, c: &mut C) -> Result<u32, u8> {
    let a = f.alt(&p.choice);
    let want = p.choice.rate;
    let mut got = None;
    let sane = |r: u32| (r != 0 && r.abs_diff(want) <= want / 2).then_some(r);
    if f.version == Version::V2 {
        if let Some((sel, pin)) = p.selector {
            let _ = c.out(uac2_set_selector(sel, f.ac_iface), &[pin]);
        }
        if let Some(clk) = p.clock {
            if f.clock_programmable(clk) {
                let _ = c.out(uac2_set_clock(clk, f.ac_iface), &want.to_le_bytes());
            }
            let mut b = [0u8; 4];
            if c.inp(uac2_get_clock(clk, f.ac_iface), &mut b).is_ok() {
                got = sane(u32::from_le_bytes(b));
            }
        }
        c.out(crate::desc::set_interface(a.iface, a.alt), &[])?;
    } else {
        c.out(crate::desc::set_interface(a.iface, a.alt), &[])?;
        if a.sr_control {
            let _ = c.out(uac1_set_rate(a.ep), &rate3(want));
            let mut b = [0u8; 3];
            if c.inp(uac1_get_rate(a.ep), &mut b).is_ok() {
                got = sane(le24(&b, 0));
            }
        }
    }
    Ok(got.unwrap_or(want))
}

/// 스트림을 멈춘 뒤 대역폭을 돌려준다(대체 설정 0 = 끝점 없음, UAC1 p.110 B.3.4.1).
pub fn stop<C: Control>(f: &AudioFn, p: &Plan, c: &mut C) -> Result<(), u8> {
    c.out(crate::desc::set_interface(f.alt(&p.choice).iface, 0), &[])
}

/// 기능 단위로 음 끄기·켜기(채널 비트마다). 장치에 맡겼으면 `true`(없거나 다 실패하면 `false` — 부른 쪽이 0 을 보낸다).
pub fn mute<C: Control>(f: &AudioFn, p: &Plan, on: bool, c: &mut C) -> bool {
    let Some((unit, bits)) = p.mute else { return false };
    let mut ok = false;
    for ch in 0..3u8 {
        if bits & (1 << ch) != 0 {
            ok |= c.out(set_mute(unit, ch, f.ac_iface), &[u8::from(on)]).is_ok();
        }
    }
    ok
}


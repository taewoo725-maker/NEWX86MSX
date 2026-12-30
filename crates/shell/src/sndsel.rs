// made in Kim.T.W. 수정일 : 2026-12-30
//! 소리 백엔드 고르기 — HDA → USB audio → virtio-snd 차례로 열어 보고, 앞이 안 되면 다음으로, 전부 안 되면 "지원 안 함".
//! 펌웨어를 모르는 부분만 여기(호스트에서 시험): 차례·사용자 안내 줄·세 백엔드를 하나로 묶는 [`Multi`](`AudioOut` 위임).
//! 하드웨어 어댑터(HDA·USB·virtio-snd 를 `AudioOut` 으로)와 실제로 여는 일은 `main.rs`. 설계: `docs\사운드_백엔드_셸연결_20261129.md`.
//!
//! 실행 중 바꾸기(2026-12-19): [`Switch`] 가 열린 백엔드를 **모두** 들고 하나만 소리를 낸다. USB 소리 장치가 꽂히면 출력 장치 목록에 바로 보이고
//! "자동"이면 곧바로 USB 로, 빠지면 곧바로 HDA 로 돌아간다([`want`]). 없는 출력(HDMI 없는 PC 의 HDMI 등)은 목록에 안 보인다([`entries`]).

use crate::audio::AudioOut;
use core::fmt::{self, Write};

/// 소리 백엔드 종류 (열어 보는 차례 = [`ORDER`])
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Hda,
    Usb,
    Virtio,
}

/// 열어 보는 차례. 앞이 안 되면 다음.
pub const ORDER: [Kind; 3] = [Kind::Hda, Kind::Usb, Kind::Virtio];

impl Kind {
    /// 사용자 안내 줄에 쓰는 이름
    pub fn name(self) -> &'static str {
        match self {
            Kind::Hda => "HDA",
            Kind::Usb => "USB audio",
            Kind::Virtio => "virtio-snd",
        }
    }
}

/// 백엔드를 못 연 이유
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Miss {
    /// 그런 장치가 없다
    Absent,
    /// 장치는 있는데 열지 못했다(짧은 영어 이유)
    Failed(&'static str),
}

/// 고른 결과: 열린 백엔드(없으면 `None`)와 앞에서 못 연 것들(차례대로)
pub struct Picked<D> {
    pub dev: Option<(Kind, D)>,
    pub misses: [Option<(Kind, Miss)>; 3],
}

/// `open` 에게 차례대로 [`ORDER`] 의 백엔드를 열어 보게 하고 처음 열린 것을 돌려준다. 하나가 열리면 그 뒤 것은 시도하지 않는다
/// (뒤 백엔드가 장치를 건드리지 않게 — 예: HDA 가 되는데 virtio-snd 를 넘겨받지 않음).
pub fn pick<D>(mut open: impl FnMut(Kind) -> Result<D, Miss>) -> Picked<D> {
    let mut misses = [None; 3];
    for (i, &k) in ORDER.iter().enumerate() {
        match open(k) {
            Ok(d) => {
                return Picked {
                    dev: Some((k, d)),
                    misses,
                };
            }
            Err(m) => misses[i] = Some((k, m)),
        }
    }
    Picked { dev: None, misses }
}

impl<D> Picked<D> {
    /// 열린 백엔드 종류
    pub fn kind(&self) -> Option<Kind> {
        self.dev.as_ref().map(|d| d.0)
    }
}

/// 부팅 화면에 한 줄로 알리는 글 (끝에 줄 바꿈 없음). 유선·무선 안내 줄과 같은 꼴:
/// - 열림: `sound: HDA` / 앞이 안 됐으면 `sound: USB audio (not usable: HDA none)`
/// - 전부 안 됨: `sound: not supported on this PC (HDA none, USB audio none, virtio-snd none) - running without sound`
pub fn write_summary<D>(w: &mut impl Write, p: &Picked<D>) -> fmt::Result {
    let mut first = true;
    let mut list = |w: &mut dyn Write, open: &str, close: &str| -> fmt::Result {
        w.write_str(open)?;
        for (k, m) in p.misses.iter().flatten() {
            if !first {
                w.write_str(", ")?;
            }
            first = false;
            match m {
                Miss::Absent => write!(w, "{} none", k.name())?,
                Miss::Failed(why) => write!(w, "{} {}", k.name(), why)?,
            }
        }
        w.write_str(close)
    };
    match p.kind() {
        Some(k) => {
            write!(w, "sound: {}", k.name())?;
            if p.misses.iter().flatten().next().is_some() {
                list(w, " (not usable: ", ")")?;
            }
            Ok(())
        }
        None => {
            w.write_str("sound: not supported on this PC")?;
            list(w, " (", ")")?;
            w.write_str(" - running without sound")
        }
    }
}

/// 저장값 `AudioOut` (9.0.23: 0 자동 · 1 스피커·라인 · 2 HDMI · 3 이어폰, R: 4 USB 소리 장치)
pub const OUT_AUTO: u8 = 0;
pub const OUT_SPEAKER: u8 = 1;
pub const OUT_HDMI: u8 = 2;
pub const OUT_EARPHONE: u8 = 3;
pub const OUT_USB: u8 = 4;

/// 이 PC 에 지금 있는 소리 출력
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Present {
    /// HDA 아날로그(스피커·라인·이어폰)
    pub speaker: bool,
    /// HDA 디지털(HDMI·DP)
    pub hdmi: bool,
    /// USB 소리 장치가 꽂혀 있음
    pub usb: bool,
    /// virtio-snd (가상 PC)
    pub virtio: bool,
}

impl Present {
    /// 창에 넘기는 비트 (1 스피커 · 2 HDMI · 4 USB · 8 virtio)
    pub const fn bits(self) -> u8 {
        self.speaker as u8 | (self.hdmi as u8) << 1 | (self.usb as u8) << 2 | (self.virtio as u8) << 3
    }
    pub const fn from_bits(b: u8) -> Self {
        Self {
            speaker: b & 1 != 0,
            hdmi: b & 2 != 0,
            usb: b & 4 != 0,
            virtio: b & 8 != 0,
        }
    }
}

/// 출력 장치 목록의 줄
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    Auto,
    Speaker,
    Hdmi,
    Usb,
}

impl Entry {
    /// 이 줄을 고르면 저장되는 값
    pub const fn value(self) -> u8 {
        match self {
            Entry::Auto => OUT_AUTO,
            Entry::Speaker => OUT_SPEAKER,
            Entry::Hdmi => OUT_HDMI,
            Entry::Usb => OUT_USB,
        }
    }
}

/// 목록에 보일 줄 (차례대로, 앞 `n` 개): "자동"은 늘, 나머지는 이 PC 에 있는 것만
pub fn entries(p: Present) -> ([Entry; 4], usize) {
    let mut e = [Entry::Auto; 4];
    let mut n = 1;
    for (ok, x) in [(p.speaker, Entry::Speaker), (p.hdmi, Entry::Hdmi), (p.usb, Entry::Usb)] {
        if ok {
            e[n] = x;
            n += 1;
        }
    }
    (e, n)
}

/// 저장값이 가리키는 줄. 그 장치가 지금 없으면 "자동" (저장값은 그대로 둔다 — 화면 출력 `VideoOut` 과 같음: 다시 꽂으면 그것으로)
pub fn shown(v: u8, p: Present) -> Entry {
    match v {
        OUT_SPEAKER | OUT_EARPHONE if p.speaker => Entry::Speaker,
        OUT_HDMI if p.hdmi => Entry::Hdmi,
        OUT_USB if p.usb => Entry::Usb,
        _ => Entry::Auto,
    }
}

/// ←·→(`step` −1·+1): 보이는 줄 안에서 다음 줄의 저장값
pub fn cycle(v: u8, p: Present, step: i32) -> u8 {
    let (e, n) = entries(p);
    let i = e[..n].iter().position(|&x| x == shown(v, p)).unwrap_or(0);
    e[(i as i32 + step).rem_euclid(n as i32) as usize].value()
}

/// 지금 소리를 낼 백엔드: USB 를 골랐거나 "자동"이면 USB(꽂혀 있을 때), 아니면 HDA, HDA 가 없으면 virtio-snd. 낼 곳이 없으면 `None`.
/// 고른 장치가 없으면 "자동"처럼 ([`shown`]).
pub fn want(v: u8, p: Present, hda: bool) -> Option<Kind> {
    let base = if hda {
        Some(Kind::Hda)
    } else if p.virtio {
        Some(Kind::Virtio)
    } else {
        None
    };
    match shown(v, p) {
        Entry::Usb => Some(Kind::Usb),
        Entry::Auto if p.usb => Some(Kind::Usb),
        Entry::Auto => base,
        Entry::Speaker | Entry::Hdmi => base,
    }
}

/// 지금 소리가 나는 줄 (창의 "소리 남" 표시): USB → USB 줄, HDA → 디지털이면 HDMI 줄·아니면 스피커 줄, virtio-snd·없음 → `None`
pub fn playing(active: Option<Kind>, digital: bool) -> Option<Entry> {
    match active? {
        Kind::Usb => Some(Entry::Usb),
        Kind::Hda if digital => Some(Entry::Hdmi),
        Kind::Hda => Some(Entry::Speaker),
        Kind::Virtio => None,
    }
}

/// 열린 백엔드를 모두 들고 하나(`active`)만 소리를 내게 한다 — 실행 중에 HDA ↔ USB 를 다시 열지 않고 바꾼다.
/// 안 쓰는 쪽도 열린 채 둬서(HDA 는 0 을 재생) USB 가 빠지면 곧바로 돌아갈 수 있다. `AudioOut` 은 `active` 에게만 위임한다.
pub struct Switch<H, U, V> {
    pub hda: Option<H>,
    pub usb: Option<U>,
    pub virtio: Option<V>,
    active: Kind,
    /// 방금 물러난 장치와, 그 링을 통째로 비울 때까지 남은 프레임
    old: Option<(Kind, u8)>,
}

macro_rules! act {
    ($s:expr, $get:ident, $d:ident => $e:expr, $none:expr) => {
        match $s.active {
            Kind::Hda => match $s.hda.$get() {
                Some($d) => $e,
                None => $none,
            },
            Kind::Usb => match $s.usb.$get() {
                Some($d) => $e,
                None => $none,
            },
            Kind::Virtio => match $s.virtio.$get() {
                Some($d) => $e,
                None => $none,
            },
        }
    };
}

impl<H, U, V> Switch<H, U, V> {
    /// 들고 있는 것 중 `active` 로 시작 (그것이 없으면 HDA → USB → virtio 차례로 있는 것). 하나도 없으면 `None`.
    pub fn new(hda: Option<H>, usb: Option<U>, virtio: Option<V>, active: Kind) -> Option<Self> {
        let mut s = Self {
            hda,
            usb,
            virtio,
            active,
            old: None,
        };
        if !s.has(active) {
            s.active = *ORDER.iter().find(|&&k| s.has(k))?;
        }
        Some(s)
    }

    /// 지금 소리를 내는 백엔드
    pub fn kind(&self) -> Kind {
        self.active
    }

    /// 그 백엔드를 들고 있나
    pub fn has(&self, k: Kind) -> bool {
        match k {
            Kind::Hda => self.hda.is_some(),
            Kind::Usb => self.usb.is_some(),
            Kind::Virtio => self.virtio.is_some(),
        }
    }
}

impl<H: AudioOut, U: AudioOut, V: AudioOut> Switch<H, U, V> {
    /// 소리를 `k` 로 옮긴다: 지금 것의 링은 재생 위치 뒤부터 짧게 줄여 0 으로([`crate::audio::fade_out_ring`] — 딱 소리·남은 소리 없이),
    /// 그다음 `k` 가 소리를 낸다. 쓰는 쪽(`Writer`)은 [`crate::audio::Writer::switched`] 로 자리를 새로 맞춰야 한다. 바꿨으면 `true`.
    pub fn switch_to(&mut self, k: Kind) -> bool {
        if k == self.active || !self.has(k) {
            return false;
        }
        act!(self, as_mut, d => crate::audio::fade_out_ring(d), ());
        self.old = Some((self.active, 6));
        self.active = k;
        true
    }
}

impl<H: AudioOut, U: AudioOut, V: AudioOut> AudioOut for Switch<H, U, V> {
    fn raw_pos(&self) -> u32 {
        act!(self, as_ref, d => d.raw_pos(), 0)
    }
    fn running(&self) -> bool {
        act!(self, as_ref, d => d.running(), false)
    }
    fn reopen(&mut self) -> bool {
        act!(self, as_mut, d => d.reopen(), false)
    }
    fn digital(&self) -> bool {
        act!(self, as_ref, d => d.digital(), false)
    }
    fn ring(&mut self) -> &mut [i16] {
        act!(self, as_mut, d => d.ring(), &mut [])
    }
    fn flush(&mut self, first: usize, count: usize) {
        act!(self, as_mut, d => d.flush(first, count), ());
    }
    fn poll(&mut self) {
        // 줄여 끈 자리까지 다 나간 뒤(약 0.1 초) 물러난 장치의 링을 비운다 — 안 비우면 그 조각이 링을 돌 때마다 되풀이해 들린다
        if let Some((k, left)) = self.old {
            self.old = (left > 0).then(|| (k, left - 1));
            if left == 0 && k != self.active {
                match k {
                    Kind::Hda => self.hda.as_mut().map(crate::audio::silence_ring),
                    Kind::Usb => self.usb.as_mut().map(crate::audio::silence_ring),
                    Kind::Virtio => self.virtio.as_mut().map(crate::audio::silence_ring),
                };
            }
        }
        act!(self, as_mut, d => d.poll(), ());
    }
}

/// 세 백엔드를 하나로: 고른 하나만 `AudioOut` 으로 위임한다. 어댑터 타입은 `main.rs`(UEFI)가 넣고, 호스트 시험은 가짜 장치를 넣는다.
pub enum Multi<H, U, V> {
    Hda(H),
    Usb(U),
    Virtio(V),
}

impl<H, U, V> Multi<H, U, V> {
    pub fn kind(&self) -> Kind {
        match self {
            Multi::Hda(_) => Kind::Hda,
            Multi::Usb(_) => Kind::Usb,
            Multi::Virtio(_) => Kind::Virtio,
        }
    }
}

macro_rules! each {
    ($s:expr, $d:ident => $e:expr) => {
        match $s {
            Multi::Hda($d) => $e,
            Multi::Usb($d) => $e,
            Multi::Virtio($d) => $e,
        }
    };
}

impl<H: AudioOut, U: AudioOut, V: AudioOut> AudioOut for Multi<H, U, V> {
    fn raw_pos(&self) -> u32 {
        each!(self, d => d.raw_pos())
    }
    fn running(&self) -> bool {
        each!(self, d => d.running())
    }
    fn reopen(&mut self) -> bool {
        each!(self, d => d.reopen())
    }
    fn digital(&self) -> bool {
        each!(self, d => d.digital())
    }
    fn ring(&mut self) -> &mut [i16] {
        each!(self, d => d.ring())
    }
    fn flush(&mut self, first: usize, count: usize) {
        each!(self, d => d.flush(first, count));
    }
    fn poll(&mut self) {
        each!(self, d => d.poll());
    }
}


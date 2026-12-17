// made in Kim.T.W. 수정일 : 2026-11-29
//! 소리 백엔드 고르기 — HDA → USB audio → virtio-snd 차례로 열어 보고, 앞이 안 되면 다음으로, 전부 안 되면 "지원 안 함".
//! 펌웨어를 모르는 부분만 여기(호스트에서 시험): 차례·사용자 안내 줄·세 백엔드를 하나로 묶는 [`Multi`](`AudioOut` 위임).
//! 하드웨어 어댑터(HDA·USB·virtio-snd 를 `AudioOut` 으로)와 실제로 여는 일은 `main.rs`. 설계: `docs\사운드_백엔드_셸연결_20261129.md`.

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


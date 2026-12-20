// made in Kim.T.W. 수정일 : 2026-12-19
//! 무선 카드 고르기 — 무선랜 카드가 둘 이상인 PC (내장 PCIe 둘 등). 켜진 무선은 늘 하나다.
//!
//! - 부팅 때 셸이 PCI 에서 무선 카드를 모두 찾아 [`Cards`] 를 만든다 (첫째 = 지금까지 쓰던 카드 = 기본 카드).
//! - 이 PC 에 기억한 카드(설정 `NetCardPc<n>=<PC 지문>,<카드>`)가 있으면 그 카드, 없으면 기본 카드만 켠다. 다른 카드는 손대지 않는다.
//! - 카드마다 설정이 따로다: 접속할 공유기·암호·부팅시 기다리는 시간·주소 설정(자동/수동과 값)·DHCP 기록.
//!   이름 없는 키(`NetSSID`·`NetPass`·`NetBootWait`·`NetWifi*`)는 늘 `NetCard=` 카드의 것이고, 다른 카드의 것은 `NetCd<n>` 칸에 둔다.
//!   예전 설정 파일(`NetCard=` 없음)의 값은 기본 카드의 것으로 본다. 시간 맞춤·시간 서버·시간대는 같이 쓴다.
//! - 창에서 고른 카드는 다음 부팅부터 쓴다 — 칩을 켜는 데 몇 초 걸리고 펌웨어(메인 코어)를 불러야 해서, 도는 동안 바꾸면 MSX 가 멈춘다.

use crate::lang::{S, tr};
use crate::settings::Lease;
use crate::toolwin::Txt;

/// 창이 보여 주는 카드 수
pub const MAX_CARDS: usize = 4;
/// 설정에 따로 두는 다른 카드 설정 수
pub const MAX_SETS: usize = 3;
/// 고른 카드를 기억하는 PC 수
pub const MAX_PCS: usize = 8;

/// 카드를 가리키는 변하지 않는 이름: PCI 번호 + 자리 (`10ec:c822@02:00.0`), USB 동글은 USB 번호 + 루트 포트·허브 경로 (`0e8d:7610@usb:p2.3`)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CardId {
    pub vendor: u16,
    pub device: u16,
    pub bus: u8,
    pub dev: u8,
    pub func: u8,
    /// USB 동글이면 (루트 포트, 허브 경로) — 이때 `bus`·`dev`·`func` 는 0
    pub usb: Option<(u8, u32)>,
}

struct Put<'a, const N: usize>(&'a mut Txt<N>);

impl<const N: usize> core::fmt::Write for Put<'_, N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0.push(s);
        Ok(())
    }
}

impl CardId {
    /// USB 동글 카드
    pub const fn usb_card(vendor: u16, device: u16, port: u8, route: u32) -> Self {
        Self { vendor, device, bus: 0, dev: 0, func: 0, usb: Some((port, route)) }
    }

    /// `10ec:c822@02:00.0` · `0e8d:7610@usb:p2.3` 읽기
    pub fn parse(s: &str) -> Option<Self> {
        let (vd, loc) = s.trim().split_once('@')?;
        let (v, d) = vd.split_once(':')?;
        if let Some(u) = loc.strip_prefix("usb:p") {
            let (p, r) = u.split_once('.')?;
            return Some(Self::usb_card(u16::from_str_radix(v, 16).ok()?, u16::from_str_radix(d, 16).ok()?, p.parse().ok()?, u32::from_str_radix(r, 16).ok()?));
        }
        let (b, df) = loc.split_once(':')?;
        let (dv, f) = df.split_once('.')?;
        Some(Self {
            vendor: u16::from_str_radix(v, 16).ok()?,
            device: u16::from_str_radix(d, 16).ok()?,
            bus: u8::from_str_radix(b, 16).ok()?,
            dev: u8::from_str_radix(dv, 16).ok()?,
            func: u8::from_str_radix(f, 16).ok()?,
            usb: None,
        })
    }

    /// `10ec:c822@02:00.0` · `0e8d:7610@usb:p2.3`
    pub fn text(&self) -> Txt<24> {
        let mut t = Txt::new();
        if let Some((p, r)) = self.usb {
            let _ = core::fmt::write(&mut Put(&mut t), format_args!("{:04x}:{:04x}@usb:p{}.{:x}", self.vendor, self.device, p, r));
            return t;
        }
        let _ = core::fmt::write(
            &mut Put(&mut t),
            format_args!("{:04x}:{:04x}@{:02x}:{:02x}.{:x}", self.vendor, self.device, self.bus, self.dev, self.func),
        );
        t
    }
}

/// 카드를 맡는 드라이버
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drv {
    /// 드라이버 블록 (`DRV\WIFI\<블록>\`, 판 번호 — 0 = 모름)
    Block(u32),
    /// 붙박이 드라이버
    BuiltIn,
}

/// 찾은 카드 하나
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Card {
    pub id: CardId,
    /// 짧은 칩 이름 (`RTL8822CE`). 모르는 칩은 빈 글 — 번호로 보임
    pub chip: &'static str,
    pub drv: Drv,
}

/// 카드의 지금 상태 (목록의 알약)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardState {
    /// 이 부팅에 켜져 쓰는 중
    InUse,
    /// 켜지 않음
    Standby,
    /// 다음 부팅에 쓸 카드로 골랐음
    Next,
    /// 이 부팅에 켜려 했지만 켜지지 않음 (무선을 안 쓰거나 칩·파일 문제)
    Off,
}

/// 이 PC 의 무선 카드 목록과 고른 것
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cards {
    list: [Option<Card>; MAX_CARDS],
    n: usize,
    /// 이 부팅에 켜려고 고른 카드
    pub boot: usize,
    /// 켜진 카드 (못 켰거나 무선을 안 쓰면 `None`)
    pub active: Option<usize>,
    /// 다음 부팅에 쓸 카드 (창에서 고름 — 처음은 `boot`)
    pub pick: usize,
    /// 고른 카드가 안 켜진 까닭 번호 (호스트의 칩 실패 단계, 0 = 모름·실패 아님)
    pub boot_fail: u16,
}

impl Default for Cards {
    fn default() -> Self {
        Self::new()
    }
}

impl Cards {
    pub const fn new() -> Self {
        Self { list: [None; MAX_CARDS], n: 0, boot: 0, active: None, pick: 0, boot_fail: 0 }
    }

    /// 카드를 더한다 (넘치면 `false`)
    pub fn push(&mut self, c: Card) -> bool {
        if self.n == MAX_CARDS {
            return false;
        }
        self.list[self.n] = Some(c);
        self.n += 1;
        true
    }

    pub fn len(&self) -> usize {
        self.n
    }

    pub fn is_empty(&self) -> bool {
        self.n == 0
    }

    /// 카드가 둘 이상 — 창에 "무선 카드" 줄을 낸다
    pub fn many(&self) -> bool {
        self.n >= 2
    }

    pub fn get(&self, i: usize) -> Option<&Card> {
        self.list.get(i)?.as_ref()
    }

    pub fn find(&self, id: CardId) -> Option<usize> {
        self.list[..self.n].iter().position(|c| c.is_some_and(|c| c.id == id))
    }

    /// 카드를 맡는 드라이버를 고친다 (블록 폴더를 본 뒤·켠 뒤)
    pub fn set_drv(&mut self, i: usize, d: Drv) {
        if let Some(Some(c)) = self.list.get_mut(i) {
            c.drv = d;
        }
    }

    /// 이 부팅에 켤 카드를 정한다 (창의 처음 고름도 같게)
    pub fn set_boot(&mut self, i: usize) {
        let i = i.min(self.n.saturating_sub(1));
        (self.boot, self.pick) = (i, i);
    }

    pub fn state(&self, i: usize) -> CardState {
        if self.active == Some(i) {
            CardState::InUse
        } else if i == self.pick && self.pick != self.boot {
            CardState::Next
        } else if i == self.boot && self.active != Some(i) {
            CardState::Off
        } else {
            CardState::Standby
        }
    }

    /// 고른 카드가 안 켜져 같은 부팅에서 다른 카드가 대신 켜졌다
    pub fn fallback(&self) -> bool {
        self.active.is_some_and(|a| a != self.boot)
    }

    /// "무선 카드" 줄에 보일 카드: 아직 고르지 않았고(처음 그대로) 대신 켜진 카드가 있으면 **실제로 도는** 카드, 아니면 고른 카드
    pub fn shown(&self) -> usize {
        match self.active {
            Some(a) if self.fallback() && self.pick == self.boot => a,
            _ => self.pick,
        }
    }

    /// 대신 쓸 때 줄 옆의 짧은 글: `MT7610U 안 켜짐, 대신 씀` (대신 쓰지 않으면 `None`)
    pub fn instead(&self) -> Option<Txt<64>> {
        if !self.fallback() || self.pick != self.boot {
            return None;
        }
        let mut c = Txt::<48>::new();
        self.chip(self.boot, &mut c);
        let mut t = Txt::new();
        let _ = crate::lang::fill(&mut Put(&mut t), tr(S::NwCardInstead), format_args!("{}", c.as_str()));
        Some(t)
    }

    /// `[`·`]`: 앞·다음 카드를 고른다 (끝에서 돌아감). 바뀌었으면 `true`
    pub fn step(&mut self, next: bool) -> bool {
        if self.n < 2 {
            return false;
        }
        let i = if next { (self.pick + 1) % self.n } else { (self.pick + self.n - 1) % self.n };
        self.set_pick(i)
    }

    /// 다음 부팅에 쓸 카드를 고른다. 바뀌었으면 `true`
    pub fn set_pick(&mut self, i: usize) -> bool {
        if i >= self.n || i == self.pick {
            return false;
        }
        self.pick = i;
        true
    }

    /// 칩 이름 (모르는 칩은 `vvvv:dddd`)
    pub fn chip(&self, i: usize, out: &mut Txt<48>) {
        let Some(c) = self.get(i) else { return };
        if c.chip.is_empty() {
            let _ = core::fmt::write(&mut Put(out), format_args!("{:04x}:{:04x}", c.id.vendor, c.id.device));
        } else {
            out.push(c.chip);
        }
    }

    /// 줄 값: `RTL8822CE · 내장`
    pub fn short(&self, i: usize) -> Txt<48> {
        let mut t = Txt::new();
        self.chip(i, &mut t);
        if self.get(i).is_some_and(|c| c.id.usb.is_some()) {
            t.push(" · USB");
        } else {
            t.push(" · ").push(tr(S::NwCardInt));
        }
        t
    }

    /// 드라이버 글: `블록 v1` · `블록` · `붙박이`
    fn drv(&self, i: usize, out: &mut Txt<96>) {
        match self.get(i).map(|c| c.drv) {
            Some(Drv::Block(v)) => {
                out.push(tr(S::NwCardBlock));
                if v > 0 {
                    let _ = core::fmt::write(&mut Put(out), format_args!(" v{v}"));
                }
            }
            Some(Drv::BuiltIn) => {
                out.push(tr(S::NwCardNative));
            }
            None => {}
        }
    }

    /// 목록의 둘째 줄: `내장 PCIe 02:00.0 · 블록 v1`
    pub fn place(&self, i: usize) -> Txt<96> {
        let mut t = Txt::new();
        let Some(c) = self.get(i) else { return t };
        if let Some((p, r)) = c.id.usb {
            let _ = core::fmt::write(&mut Put(&mut t), format_args!("USB p{p}.{r:x} · "));
        } else {
            t.push(tr(S::NwCardInt));
            let _ = core::fmt::write(&mut Put(&mut t), format_args!(" PCIe {:02x}:{:02x}.{:x} · ", c.id.bus, c.id.dev, c.id.func));
        }
        self.drv(i, &mut t);
        t
    }

    pub fn state_text(&self, i: usize) -> &'static str {
        tr(match self.state(i) {
            CardState::InUse => S::NwCardInuse,
            CardState::Standby => S::NwCardWait,
            CardState::Next => S::NwCardNext,
            CardState::Off => S::NwCardOff,
        })
    }

    /// 상태의 진단 줄: `RTL8822CE (내장, 블록) 사용 중 · AX210 (내장, 붙박이) 대기`.
    /// 고른 카드가 안 켜져 대신 쓰면 그것부터: `MT7610U (USB) 안 켜짐 (code 70) → RTL8822CE (내장, 블록) 사용 중`
    pub fn diag(&self) -> Txt<160> {
        let mut t = Txt::new();
        let fb = self.fallback();
        let order = |k: usize| -> usize {
            // 대신 쓸 때: 안 켜진 카드 → 켜진 카드 → 나머지
            match (fb, self.active) {
                (true, Some(a)) => match k {
                    0 => self.boot,
                    1 => a,
                    _ => (0..self.n).filter(|&i| i != self.boot && i != a).nth(k - 2).unwrap_or(0),
                },
                _ => k,
            }
        };
        for k in 0..self.n {
            let i = order(k);
            if fb && k == 0 {
                let mut c = Txt::<48>::new();
                self.chip(i, &mut c);
                t.push(c.as_str()).push(" (");
                t.push(if self.get(i).is_some_and(|c| c.id.usb.is_some()) { "USB" } else { tr(S::NwCardInt) });
                t.push(") ").push(self.state_text(i));
                if self.boot_fail != 0 {
                    let _ = core::fmt::write(&mut Put(&mut t), format_args!(" (code {})", self.boot_fail));
                }
                t.push(" \u{2192} ");
                continue;
            }
            if k > 0 && !(fb && k == 1) {
                t.push(" · ");
            }
            let mut c = Txt::<48>::new();
            self.chip(i, &mut c);
            let mut d = Txt::<96>::new();
            if self.get(i).is_some_and(|c| c.id.usb.is_some()) {
                d.push("USB, ");
            } else {
                d.push(tr(S::NwCardInt)).push(", ");
            }
            match self.get(i).map(|c| c.drv) {
                Some(Drv::Block(_)) => d.push(tr(S::NwCardBlock)),
                _ => d.push(tr(S::NwCardNative)),
            };
            t.push(c.as_str()).push(" (").push(d.as_str()).push(") ").push(self.state_text(i));
        }
        t
    }
}

/// 카드 하나의 설정 (이름 없는 키의 주인이 아닌 카드 — 설정 파일 `NetCd<n>`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardSet {
    pub id: CardId,
    pub ssid: [u8; 32],
    pub ssid_len: u8,
    pub pass: [u8; 63],
    pub pass_len: u8,
    /// 부팅시 기다리는 시간 (`NetBootWait`)
    pub wait: Option<u8>,
    /// 주소 설정 (`NetWifiManual`·`NetWifiIP`·`NetWifiMask`·`NetWifiGW`·`NetWifiDNS`)
    pub manual: Option<bool>,
    pub ip: Option<[u8; 4]>,
    pub mask: Option<[u8; 4]>,
    pub gw: Option<[u8; 4]>,
    pub dns: Option<[u8; 4]>,
    /// DHCP 기록 (`NetWifiLease`)
    pub lease: Option<Lease>,
}

impl CardSet {
    pub const fn new(id: CardId) -> Self {
        Self { id, ssid: [0; 32], ssid_len: 0, pass: [0; 63], pass_len: 0, wait: None, manual: None, ip: None, mask: None, gw: None, dns: None, lease: None }
    }

    pub fn ssid(&self) -> &str {
        core::str::from_utf8(&self.ssid[..usize::from(self.ssid_len).min(32)]).unwrap_or("")
    }

    pub fn pass(&self) -> &str {
        core::str::from_utf8(&self.pass[..usize::from(self.pass_len).min(63)]).unwrap_or("")
    }

    pub fn set_ssid(&mut self, s: &str) {
        let s = s.trim_end_matches(['\r', '\n']);
        if s.len() <= 32 {
            self.ssid[..s.len()].copy_from_slice(s.as_bytes());
            self.ssid_len = s.len() as u8;
        }
    }

    pub fn set_pass(&mut self, s: &str) {
        let s = s.trim_end_matches(['\r', '\n']);
        if s.len() <= 63 {
            self.pass[..s.len()].copy_from_slice(s.as_bytes());
            self.pass_len = s.len() as u8;
        }
    }
}

/// `NetCd<n>`·`NetCd<n>S`·`NetCd<n>P`·`NetCd<n>L` 키 → (칸, 꼬리 글자: 0 = 머리 줄)
pub fn set_key(k: &str) -> Option<(usize, u8)> {
    let r = k.strip_prefix("NetCd")?.as_bytes();
    let (&d, tail) = r.split_first()?;
    let i = usize::from(d.checked_sub(b'0')?);
    if i >= MAX_SETS {
        return None;
    }
    match tail {
        [] => Some((i, 0)),
        [t @ (b'S' | b'P' | b'L')] => Some((i, *t)),
        _ => None,
    }
}

/// `NetCardPc<n>` 키 → 칸
pub fn pc_key(k: &str) -> Option<usize> {
    let r = k.strip_prefix("NetCardPc")?.as_bytes();
    match r {
        [d] if d.is_ascii_digit() && usize::from(d - b'0') < MAX_PCS => Some(usize::from(d - b'0')),
        _ => None,
    }
}

/// `<16 hex>,<카드>` 읽기 (`NetCardPc<n>` 값)
pub fn parse_pc(v: &str) -> Option<([u8; 8], CardId)> {
    let (h, id) = v.trim().split_once(',')?;
    let b = h.trim().as_bytes();
    if b.len() != 16 {
        return None;
    }
    let mut pc = [0u8; 8];
    for (i, o) in pc.iter_mut().enumerate() {
        *o = u8::from_str_radix(core::str::from_utf8(&b[2 * i..2 * i + 2]).ok()?, 16).ok()?;
    }
    Some((pc, CardId::parse(id)?))
}


// made in Kim.T.W. 수정일 : 2026-12-30
//! USB 장치를 뺐다 다시 꽂기. IO 코어가 이따금(0.5 초) [`Xhci::watch_stick`]·[`Xhci::watch_new`] 와 빠짐 살피기
//! ([`Xhci::watch_pad`]·[`Xhci::watch_kbd`]·[`Xhci::watch_mouse`])를 부른다. 펌웨어를 부르지 않고 메모리를 새로 잡지 않는다:
//! 처음 열거 때(또는 넘겨받기 전에 빈 손잡이로) 잡은 버퍼·링을 그대로 써서 슬롯·주소·끝점을 다시 만든다.
//!
//! - 빠짐: 장치가 꽂힌 자리(루트 포트 또는 허브 포트)에 연결이 없거나 "연결 바뀜"이 섰다 → 슬롯을 돌려주고 손잡이는 빈 채로 둔다.
//!   꽂혀 있는 동안에는 그 자리 하나만 본다.
//! - 꽂힘: **비어 있던** 자리(루트 포트나 아는 허브의 포트)에 두 번 이어 연결이 보이면 주소를 주고 설정 서술자로 종류를 본다
//!   (`usb_host::hotplug::classify` — 처음 열거와 같은 순서): USB 메모리면 저장장치 손잡이에, 키보드·마우스(무선 수신기는 둘 다)면
//!   빈 키보드·마우스 손잡이에, 게임패드면 빈 패드 손잡이에 붙인다. 쓸 수 없거나 빈 손잡이가 없으면 슬롯을 돌려주고 둔다.

use super::*;

/// 지켜보는 자리 묶음 수: 루트(0) + 들고 있는 장치(허브) 칸
const GROUPS: usize = DEVS + 1;
/// 한 묶음에서 보는 포트 수
const PORTS: u8 = 32;

/// 새로 꽂힌 장치를 무엇으로 붙였나 ([`StickEvent::Device`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Attach {
    Kbd,
    Mouse,
    /// 키보드+마우스 (무선 수신기)
    KbdMouse,
    Pad,
    /// USB 오디오(재생) — 빈 버퍼(`AudioSlot`)에 붙임
    Audio,
    /// 허브 (그 뒤 장치는 다음 살피기부터 하나씩 붙는다)
    Hub,
    /// 쓸 수 있는 장치인데 빈 손잡이가 없다
    NoSpare,
    /// 쓰지 않는 장치 (또는 저장장치 손잡이가 모두 차 있는 USB 메모리)
    Other,
}

impl Attach {
    /// 기록 줄에 쓰는 이름
    pub fn name(self) -> &'static str {
        match self {
            Self::Kbd => "kbd",
            Self::Mouse => "mouse",
            Self::KbdMouse => "kbd+mouse",
            Self::Pad => "pad",
            Self::Audio => "audio",
            Self::Hub => "hub",
            Self::NoSpare => "out of spare handles",
            Self::Other => "other",
        }
    }

    /// 손잡이에 붙였나
    pub fn taken(self) -> bool {
        matches!(self, Self::Kbd | Self::Mouse | Self::KbdMouse | Self::Pad | Self::Audio | Self::Hub)
    }
}

/// [`Xhci::watch_stick`]·[`Xhci::watch_new`] 가 알려 주는 일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickEvent {
    /// 스틱이 빠졌다
    Removed,
    /// 저장장치를 다시 잡았다. 같은 볼륨인지는 부른 쪽이 확인한다
    Attached,
    /// 새로 꽂힌 것에 주소를 주지 못했다(또는 저장장치로 켜지 못했다)
    Failed(Error),
    /// 새로 꽂힌 것이 저장장치가 아니었다: 무엇으로 붙였나와 (제조사, 제품)
    Device { what: Attach, vid: u16, pid: u16 },
}

/// 새로 꽂힌 것이 저장장치가 아닐 때 붙일 빈 손잡이들 (붙어 있는 것은 건너뛴다).
pub struct Takers<'a, 'p> {
    pub pads: &'a mut [Option<&'p mut Pad>],
    pub kbds: &'a mut [Option<Kbd>],
    pub mice: &'a mut [Option<Mouse>],
    /// USB 오디오 자리 (소리를 켜지 않았으면 `None`)
    pub audio: Option<&'a mut audio::AudioSlot>,
}

/// 빠진 장치의 자리와 돌려준 슬롯 ([`Replug::mark_empty`] 에 넘긴다)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gone {
    group: usize,
    port: u8,
    /// 빠진 장치의 (옛) 슬롯 — 같은 장치를 쓰던 수신기 마우스 쪽을 [`Mouse::drop_shared`] 로 치울 때
    pub slot: u8,
}

/// 들고 있는 허브 하나의 켠 뒤 상태
#[derive(Clone, Copy, Default)]
pub(super) struct HubSt {
    /// 허브째 빠졌다: 그 뒤 장치는 모두 빠진 것으로 본다
    lost: bool,
    /// 빠진 허브의 자리를 다시 꽂힌 자리로 한 번 알렸다
    told: bool,
    /// 새로 붙인 허브: 지켜보기가 그 포트들을 모두 빈 자리로 보고 시작해야 한다
    fresh: bool,
}

/// 지켜보기 상태.
#[derive(Default)]
pub struct Replug {
    /// 비어 있던 포트(비트 = 포트 번호 - 1)
    empty: [u32; GROUPS],
    /// 지난번에 새 연결이 보인 포트(두 번 이어 보여야 잡는다)
    seen: [u32; GROUPS],
    /// 자리마다 다시 잡기에 이어 실패한 횟수 (그 자리가 비면 0)
    failed: [[u8; PORTS as usize]; GROUPS],
}

impl Gone {
    /// 빠진 자리 (묶음, 포트)와 돌려준 슬롯
    pub(super) fn at(group: usize, port: u8, slot: u8) -> Self {
        Self { group, port, slot }
    }
}

impl Replug {
    /// 장치가 빠진 자리를 빈 자리로 적는다(아주 빨리 다시 꽂아도 새 장치로 보게).
    pub fn mark_empty(&mut self, g: Gone) {
        if g.group < GROUPS && (1..=PORTS).contains(&g.port) {
            self.empty[g.group] |= 1 << (g.port - 1);
        }
    }
}

/// 새 장치를 잡을 때 쓰는 빈 장치 버퍼 (저장장치 손잡이가 모두 차 있을 때 [`Xhci::watch_new`] 가 쓴다)
pub struct Holder {
    d: Dev,
}

impl Holder {
    pub fn free(self, t: &BspToken) {
        self.d.free(t);
    }
}

/// 막 꽂혀 아직 준비가 안 된 장치를 위해 다시 해 보는 횟수
const TRIES: u8 = 3;
/// 꽂힌 채 죽은 저장장치를 다시 잡아 보는 횟수 한도
const REVIVES: u8 = 3;

/// 포트 하나의 지금 모습
struct Look {
    connected: bool,
    changed: bool,
}

/// 리셋한 포트의 (루트 포트, 속도, 경로, 번역기, 층)
type Place = (u8, Speed, u32, Option<(u8, u8)>, u8);

impl Xhci {
    /// 빈 장치 버퍼 한 벌 (메인 코어, 넘겨받기 전에)
    pub fn spare_holder(&mut self, t: &BspToken) -> Option<Holder> {
        self.spare_dev(t).map(|d| Holder { d })
    }

    /// 스틱 `m` 의 자리와 빈 자리들을 한 번 살핀다. 기다림은 다시 잡을 때만(대개 수백 ms) 있다.
    /// `other` 는 다른 쪽 USB 메모리 손잡이(있으면): 그 자리는 건드리지 않는다(연결 바뀜 표시를 대신 지우지 않게).
    /// `take` 는 새로 꽂힌 것이 저장장치가 아닐 때 붙일 빈 손잡이들.
    #[allow(clippy::needless_range_loop)] // 묶음 번호는 배열 자리이면서 포트를 읽는 곳
    pub fn watch_stick(&mut self, m: &mut Msc, st: &mut Replug, other: Option<&Msc>, take: &mut Takers<'_, '_>) -> Option<StickEvent> {
        if self.dead {
            return None;
        }
        let taken = other.filter(|o| o.d.slot != 0).map(|o| self.place_of(&o.d));
        if m.d.slot != 0 {
            // 꽂혀 있는 것으로 알고 있다: 그 자리 하나만 본다(허브가 답하지 않으면 아무것도 하지 않는다)
            let at = self.place_of(&m.d);
            let l = self.look(at.0, at.1)?;
            if l.connected && !l.changed {
                // 꽂힌 채 죽은 장치(복구 실패): 빠진 것처럼 치우고 같은 자리에서 다시 잡아 본다 — 한 번의 오류가 끌 때까지 이어지지 않게.
                // 켜 있는 동안 [`REVIVES`] 번까지만 (그 뒤에는 빠질 때까지 둔다)
                if !m.dead || m.revived >= REVIVES {
                    return None;
                }
                m.revived += 1;
                dnote!("stick dead but connected - retaking (try {})", m.revived);
            }
            dnote!("stick removed p{} r{:X} slot={}", m.d.port, m.d.route, m.d.slot);
            m.dead = true;
            self.disable_slot(m.d.slot);
            m.d.slot = 0;
            // 다시 꽂힐 수 있는 자리: 지금 빈 포트들 + 스틱이 있던 자리(아주 빨리 다시 꽂은 경우)
            *st = Replug::default();
            for g in 0..GROUPS {
                for p in 1..=self.group_ports(g) {
                    if taken == Some((g, p)) {
                        continue;
                    }
                    let Some(l) = self.look(g, p) else { break };
                    if !l.connected {
                        st.empty[g] |= 1 << (p - 1);
                    }
                }
            }
            st.empty[at.0] |= 1 << (at.1 - 1);
            return Some(StickEvent::Removed);
        }
        // 제자리 살리기가 실패해 빈 손잡이가 됐다: 빠진 것으로 알리고 그 자리를 다시 잡아 본다 (횟수 한도까지)
        if let Some((g, p)) = m.lost_at.take() {
            if m.revived < REVIVES && g < GROUPS {
                m.revived += 1;
                st.empty[g] |= 1 << (p - 1);
                st.failed[g][usize::from(p) - 1] = 0;
            }
            return Some(StickEvent::Removed);
        }
        // 비어 있던 자리에 새로 꽂힌 것이 있는지 본다
        let (g, p) = self.next_new(st, &[taken])?;
        let r = self.attach_stick(m, g, p, take);
        dnote!("stick attach g{g} p{p} {r:?} {:04X}:{:04X} blocks={}", m.d.device.vendor, m.d.device.product, m.blocks);
        Some(match r {
            Ok(None) => StickEvent::Attached,
            Ok(Some((what, vid, pid))) => StickEvent::Device { what, vid, pid },
            Err(e) => {
                Self::retry_later(st, g, p, e);
                StickEvent::Failed(e)
            }
        })
    }

    /// 저장장치 손잡이가 모두 차 있을 때(USB 메모리 둘): 빈 자리에 새로 꽂힌 키보드·마우스·패드를 `h` 로 잡아 빈 손잡이에 붙인다.
    /// `sticks` 의 자리는 건드리지 않는다. 쓰지 않는 동안 상태(`st`)는 부른 쪽이 비워 둔다(오래된 빈 자리 표시로 꽂혀 있던 장치를 다시 리셋하지 않게).
    pub fn watch_new(&mut self, h: &mut Holder, st: &mut Replug, sticks: [Option<&Msc>; 2], take: &mut Takers<'_, '_>) -> Option<StickEvent> {
        if self.dead {
            return None;
        }
        let skip = sticks.map(|m| m.filter(|m| m.d.slot != 0).map(|m| self.place_of(&m.d)));
        let (g, p) = self.next_new(st, &skip)?;
        let r = (|| {
            let at = self.reset_place(g, p)?;
            let slot = self.command(Trb::enable_slot())?.slot_id();
            if let Err(e) = self.readdress(&mut h.d, slot, at) {
                self.disable_slot(slot);
                h.d.slot = 0;
                return Err(e);
            }
            Ok(self.adopt_any(&mut h.d, slot, take))
        })();
        dnote!("usb new g{g} p{p} {r:?}");
        Some(match r {
            Ok((what, vid, pid)) => StickEvent::Device { what, vid, pid },
            Err(e) => {
                Self::retry_later(st, g, p, e);
                StickEvent::Failed(e)
            }
        })
    }

    /// 비어 있던 자리 중 두 번 이어 연결이 보인 첫 자리 (묶음, 포트). `skip` 의 자리는 보지 않는다(다른 손잡이가 지켜보는 곳).
    #[allow(clippy::needless_range_loop)] // 묶음 번호는 배열 자리이면서 포트를 읽는 곳
    fn next_new(&mut self, st: &mut Replug, skip: &[Option<(usize, u8)>]) -> Option<(usize, u8)> {
        for g in 0..GROUPS {
            if g > 0 && core::mem::take(&mut self.hub_st[g - 1].fresh) {
                (st.empty[g], st.seen[g], st.failed[g]) = (u32::MAX, 0, [0; PORTS as usize]);
            }
            for p in 1..=self.group_ports(g) {
                let bit = 1u32 << (p - 1);
                if skip.contains(&Some((g, p))) {
                    continue;
                }
                let Some(l) = self.look(g, p) else { break };
                if !l.connected {
                    st.empty[g] |= bit;
                    st.seen[g] &= !bit;
                    st.failed[g][usize::from(p) - 1] = 0; // 자리가 비면 다음 장치는 처음부터 다시 해 본다
                    continue;
                }
                if st.empty[g] & bit == 0 {
                    if !self.hub_back(g, p) {
                        continue; // 원래부터 꽂혀 있던 장치
                    }
                    st.empty[g] |= bit; // 허브를 아주 빨리 뺐다 꽂았다
                }
                if st.seen[g] & bit == 0 {
                    st.seen[g] |= bit; // 접점이 안정되게 다음 번까지 기다린다
                    continue;
                }
                st.seen[g] &= !bit;
                st.empty[g] &= !bit; // 한 번만 해 본다(다시 빠지면 또 해 본다)
                return Some((g, p));
            }
        }
        None
    }

    /// 잡기에 실패했을 때: 지원 안 하는 장치는 두고, 그 밖의 실패(막 꽂혀 준비 안 됨 등)는 몇 번 더 해 본다.
    fn retry_later(st: &mut Replug, g: usize, p: u8, e: Error) {
        let n = &mut st.failed[g][usize::from(p) - 1];
        *n = n.saturating_add(1);
        if *n < TRIES && !matches!(e, Error::Unsupported(_)) {
            st.empty[g] |= 1 << (p - 1);
        }
    }

    /// 패드가 빠졌는지 본다. 빠졌으면 슬롯을 돌려주고 그 자리를 알려 준다(부른 쪽이 지켜보기 상태들에 [`Replug::mark_empty`]).
    pub fn watch_pad(&mut self, pad: &mut Pad) -> Option<Gone> {
        let g = self.watch_pipe(&mut pad.pipe)?;
        dnote!("pad removed g{} p{} slot={}", g.group, g.port, g.slot);
        Some(g)
    }

    /// 키보드(무선 수신기면 그 장치 전체)가 빠졌는지 본다. 같은 장치의 마우스 쪽은 부른 쪽이 [`Mouse::drop_shared`] 로 치운다.
    pub fn watch_kbd(&mut self, k: &mut Kbd) -> Option<Gone> {
        let g = self.watch_pipe(&mut k.pipe)?;
        dnote!("kbd removed g{} p{} slot={}", g.group, g.port, g.slot);
        Some(g)
    }

    /// 마우스가 빠졌는지 본다 (수신기의 마우스 쪽은 키보드 쪽이 본다).
    pub fn watch_mouse(&mut self, m: &mut Mouse) -> Option<Gone> {
        let g = self.watch_pipe(&mut m.pipe)?;
        dnote!("mouse removed g{} p{} slot={}", g.group, g.port, g.slot);
        Some(g)
    }

    /// 붙어 있던 USB 오디오가 빠졌는지 본다. 빠졌으면 슬롯을 돌려주고 버퍼를 `slot.spare` 로 되돌린 뒤 (그 자리, 돌고 있었나)를 알려 준다.
    /// 끝점째 사라지므로 더 보내는 TD 가 없다(남는 소리 없음). 부른 쪽이 공유 링 사본을 0 으로 비우고 자리를 [`Replug::mark_empty`] 에 알린다.
    pub fn watch_audio(&mut self, slot: &mut audio::AudioSlot) -> Option<(Gone, bool)> {
        if self.dead {
            return None;
        }
        let a = slot.dev.as_ref()?;
        if a.dev().slot == 0 {
            return None;
        }
        let at = self.place_of(a.dev());
        let l = self.look(at.0, at.1)?;
        if l.connected && !l.changed {
            return None;
        }
        let a = slot.dev.take()?;
        let (was_running, old_slot) = (a.running(), a.dev().slot);
        self.disable_slot(old_slot);
        self.purge_slot(old_slot);
        slot.spare = a.into_spare();
        dnote!("audio removed g{} p{} slot={}", at.0, at.1, old_slot);
        Some((Gone::at(at.0, at.1, old_slot), was_running))
    }

    fn watch_pipe(&mut self, p: &mut HidPipe) -> Option<Gone> {
        if self.dead || p.slot == 0 || p.shared {
            return None;
        }
        let at = p.d.as_ref().map(|d| self.place_of(d))?;
        let l = self.look(at.0, at.1)?;
        if l.connected && !l.changed {
            return None;
        }
        let slot = p.slot;
        self.disable_slot(slot);
        self.purge_slot(slot);
        p.detach();
        Some(Gone { group: at.0, port: at.1, slot })
    }

    /// `d` 가 꽂힌 자리 (묶음, 포트)
    fn place_of(&self, d: &Dev) -> (usize, u8) {
        match self.parent_of(d) {
            None => (0, d.port),
            Some((i, p)) => (i + 1, p),
        }
    }

    /// 묶음 `g`(0 = 루트, 그 밖 = 칸 `g-1` 의 허브)의 포트 수.
    fn group_ports(&self, g: usize) -> u8 {
        if g == 0 { self.ports.min(PORTS) } else { self.hub_port_count(g - 1) }
    }

    fn look(&mut self, g: usize, p: u8) -> Option<Look> {
        if g == 0 { self.look_root(p) } else { self.look_hub(g - 1, p) }
    }

    /// `d` 가 허브 뒤에 있으면 (그 허브의 칸, 허브 포트).
    fn parent_of(&self, d: &Dev) -> Option<(usize, u8)> {
        if d.tier == 0 {
            return None;
        }
        let shift = 4 * u32::from(d.tier - 1);
        let (route, port) = (d.route & !(0xf << shift), ((d.route >> shift) & 0xf) as u8);
        let is = |h: &Option<Dev>| h.as_ref().is_some_and(|h| h.hub_ports != 0 && h.port == d.port && h.tier == d.tier - 1 && h.route == route);
        // 같은 자리에 빠진 허브와 새 허브가 함께 있으면 새 것을
        let i = (0..DEVS).find(|&i| !self.hub_st[i].lost && is(&self.devs[i])).or_else(|| (0..DEVS).find(|&i| is(&self.devs[i])))?;
        Some((i, port))
    }

    fn look_root(&mut self, p: u8) -> Option<Look> {
        let sc = self.portsc(p);
        if sc == u32::MAX {
            return None;
        }
        let changed = sc & PORTSC_CSC != 0;
        if sc & PORTSC_CCS != 0 && sc != u32::MAX {
            self.gone_ports[usize::from(p)] = false; // 연결이 보인다(다시 꽂음)
        }
        if changed {
            self.root_chg[usize::from(p)] = true;
            self.set_portsc(p, (sc & PORTSC_KEEP) | PORTSC_CSC);
        }
        Some(Look { connected: sc & PORTSC_CCS != 0, changed })
    }

    /// 칸 `i` 의 장치가 허브면 포트 수(아니면 0).
    fn hub_port_count(&self, i: usize) -> u8 {
        if self.hub_st[i].lost {
            return 0;
        }
        self.devs[i].as_ref().map_or(0, |h| h.hub_ports.min(15))
    }

    /// 칸 `i` 허브의 포트 상태(허브가 답하지 않으면 `None`). 연결 바뀜 표시는 지운다.
    fn look_hub(&mut self, i: usize, port: u8) -> Option<Look> {
        const GONE: Look = Look { connected: false, changed: true };
        if self.hub_st[i].lost || self.hub_unplugged(i, false) {
            return Some(GONE);
        }
        let r = self.ask_hub(i, port);
        if r.is_none() && self.hub_unplugged(i, true) {
            return Some(GONE);
        }
        r
    }

    /// 칸 `i` 의 허브가 빠졌는지 그 윗자리로 가려 표시한다. `silent` = 방금 허브가 답하지 않았다(그때는 "연결 바뀜"도 빠진 것으로 — 아주 빨리 뺐다 꽂음).
    fn hub_unplugged(&mut self, i: usize, silent: bool) -> bool {
        let Some((port, up)) = self.devs[i].as_ref().map(|h| (h.port, self.parent_of(h))) else { return false };
        let sc = self.portsc(port);
        let gone = match up {
            _ if sc != u32::MAX && sc & PORTSC_CCS == 0 => true,
            Some((u, _)) if self.hub_st[u].lost => true,
            _ if !silent => false,
            None => self.root_chg[usize::from(port)] || (sc != u32::MAX && sc & PORTSC_CSC != 0),
            Some((u, p)) => self.look_hub(u, p).is_some_and(|l| !l.connected || l.changed),
        };
        if gone {
            dnote!("hub removed p{port} i{i}");
            self.hub_st[i] = HubSt { lost: true, told: false, fresh: false };
        }
        gone
    }

    /// 자리 (묶음, 포트)가 빠진 허브의 자리인가 (허브마다 한 번만 `true`)
    fn hub_back(&mut self, g: usize, p: u8) -> bool {
        for i in 0..DEVS {
            if self.hub_st[i].lost && !self.hub_st[i].told && self.devs[i].as_ref().is_some_and(|h| self.place_of(h) == (g, p)) {
                self.hub_st[i].told = true;
                return true;
            }
        }
        false
    }

    /// 켠 뒤에 꽂을 허브용 빈 버퍼 `n` 벌 (메인 코어, 넘겨받기 전에). USB3 허브 하나는 USB2 쪽까지 둘을 쓴다
    pub fn spare_hubs(&mut self, t: &BspToken, n: usize) {
        for _ in 0..n {
            if !self.devs.iter().any(Option::is_none) {
                return;
            }
            let Some(d) = self.spare_dev(t) else { return };
            self.keep(d);
        }
    }

    /// 주소를 준 허브 `d` 를 설정해 들고 있는 칸에 넣는다. `d` 에는 그 칸의 빈 버퍼가 남는다. 그 뒤 장치는 다음 살피기들이 붙인다.
    fn adopt_hub(&mut self, d: &mut Dev, config_value: u8) -> Result<(), Error> {
        if d.tier >= 4 {
            return Err(Error::Unsupported("hub nesting too deep"));
        }
        // 같은 자리의 빠진 허브 → 빈 버퍼 → 다른 빠진 허브
        let same = |h: &Dev| h.port == d.port && h.route == d.route && h.tier == d.tier;
        let lost = |x: &Self, i: usize| x.hub_st[i].lost;
        let i = (0..DEVS)
            .find(|&i| lost(self, i) && self.devs[i].as_ref().is_some_and(same))
            .or_else(|| (0..DEVS).find(|&i| self.devs[i].as_ref().is_some_and(|h| h.slot == 0 && h.port == 0)))
            .or_else(|| (0..DEVS).find(|&i| lost(self, i)))
            .ok_or(Error::Unsupported("no spare hub buffer"))?;
        if d.speed.is_super() {
            let (ports, _) = self.hub3_configure(d, config_value)?;
            let _ = d.control_out(self, hub_mod::set_hub_depth(d.tier));
            for p in 1..=ports {
                let _ = d.control_out(self, hub_mod::set_port_feature(p, hub_mod::feature::PORT_POWER));
            }
        } else {
            self.hub_configure(d, config_value)?;
            self.hub_power(d);
        }
        if let Some(h) = self.devs[i].as_mut() {
            core::mem::swap(h, d);
        }
        // 옛 허브의 슬롯은 이제야 돌려준다 (그 뒤 장치들은 앞선 살피기에서 이미 치웠다)
        if d.slot != 0 {
            self.disable_slot(d.slot);
        }
        (d.slot, d.port, d.hub_ports) = (0, 0, 0);
        self.hub_st[i] = HubSt { lost: false, told: false, fresh: true };
        Ok(())
    }

    fn ask_hub(&mut self, i: usize, port: u8) -> Option<Look> {
        let mut h = self.devs[i].take()?;
        let mut st = [0u8; 4];
        let r = h.control_in(self, hub_mod::get_port_status(port), &mut st);
        let ps = hub_mod::parse_port_status(&st);
        if r.is_ok() && ps.c_connection {
            let _ = h.control_out(self, hub_mod::clear_port_feature(port, hub_mod::feature::C_PORT_CONNECTION));
        }
        self.devs[i] = Some(h);
        r.ok().map(|()| Look { connected: ps.connected, changed: ps.c_connection })
    }

    /// 묶음 `g`(0 = 루트)의 포트 `p` 를 리셋하고 거기 붙은 저장장치를 `m` 에 잡는다(`Ok(None)`).
    /// 저장장치가 아니면 `take` 의 빈 손잡이에 붙여 보고 무엇이었는지 돌려준다(`Ok(Some(..))`, 붙이지 못했으면 슬롯은 돌려준 뒤).
    /// 실패하면 슬롯을 돌려주고 `m` 은 빈 상태로 남는다.
    fn attach_stick(&mut self, m: &mut Msc, g: usize, p: u8, take: &mut Takers<'_, '_>) -> Result<Option<(Attach, u16, u16)>, Error> {
        let at = self.reset_place(g, p)?;
        let slot = self.command(Trb::enable_slot())?.slot_id();
        let r = self.revive(m, slot, at);
        if let Err(Error::Unsupported(_)) = r
            && m.d.slot == slot
        {
            // 주소는 받았고 저장장치가 아니다(또는 저장장치로 켤 수 없다): 키보드·마우스·패드로 붙여 본다
            m.dead = true;
            let got = self.adopt_any(&mut m.d, slot, take);
            m.d.slot = 0;
            return Ok(Some(got));
        }
        if r.is_err() {
            m.dead = true;
            self.disable_slot(slot);
            m.d.slot = 0;
        }
        r.map(|()| None)
    }

    /// 주소를 준 장치 `d`(슬롯 `slot`)를 종류에 맞는 빈 손잡이에 붙인다. 붙이면 `d` 에는 손잡이의 빈 버퍼가 남는다.
    /// 붙이지 못하면 슬롯을 돌려준다. 돌려주는 값 = (무엇으로, 제조사, 제품).
    fn adopt_any(&mut self, d: &mut Dev, slot: u8, take: &mut Takers<'_, '_>) -> (Attach, u16, u16) {
        let (vid, pid) = (d.device.vendor, d.device.product);
        let cfg = d.cfg;
        d.hub_ports = 0;
        if let Some((cv, ..)) = desc::find_hub(&cfg[..d.cfg_len]) {
            let r = self.adopt_hub(d, cv);
            dnote!("usb new hub {vid:04X}:{pid:04X} {r:?}");
            if r.is_err() {
                self.disable_slot(slot);
                self.purge_slot(slot);
            }
            d.slot = 0;
            return (if r.is_ok() { Attach::Hub } else { Attach::Other }, vid, pid);
        }
        let kind = hotplug::classify(&cfg[..d.cfg_len]);
        let what = match kind {
            hotplug::NewDev::KbdMouse { .. } | hotplug::NewDev::Kbd(_) | hotplug::NewDev::Mouse(_) => match self.adopt_input(d, &kind, take.kbds, take.mice) {
                Ok(Some(a)) => a,
                Ok(None) => Attach::NoSpare,
                Err(e) => {
                    dnote!("usb new {vid:04X}:{pid:04X} {kind:?} setup failed {e:?}");
                    Attach::Other
                }
            },
            hotplug::NewDev::MaybePad => match take.pads.iter_mut().flatten().find(|p| !p.attached()) {
                Some(pad) => match self.adopt_pad(d, pad) {
                    Ok(()) => Attach::Pad,
                    Err(_) => Attach::Other,
                },
                None => Attach::NoSpare,
            },
            hotplug::NewDev::Audio => match take.audio.as_deref_mut() {
                Some(slot) if slot.spare.is_some() => match self.adopt_audio(d, slot) {
                    Ok(()) => Attach::Audio,
                    Err(e) => {
                        dnote!("usb new {vid:04X}:{pid:04X} audio setup failed {e:?}");
                        Attach::Other
                    }
                },
                _ => Attach::NoSpare,
            },
            hotplug::NewDev::Stick | hotplug::NewDev::Other => {
                if let Some(id) = usb_host::usbwifi::lookup(vid, pid) {
                    // USB 무선 동글: 도는 동안에는 붙이지 않는다 (무선 카드는 다음 부팅부터 — wificard.rs)
                    dnote!("usb new {vid:04X}:{pid:04X} = USB Wi-Fi {} (not used while running; no USB Wi-Fi block yet)", id.chip);
                }
                Attach::Other
            }
        };
        if !what.taken() {
            self.disable_slot(slot);
            self.purge_slot(slot);
        }
        d.slot = 0; // 붙였으면 손잡이의 빈 버퍼, 아니면 돌려준 슬롯
        (what, vid, pid)
    }

    /// 묶음 `g`(0 = 루트)의 포트 `p` 를 리셋한다.
    fn reset_place(&mut self, g: usize, p: u8) -> Result<Place, Error> {
        if g == 0 {
            if !self.port_reset(p, false) {
                return Err(Error::Timeout("port reset"));
            }
            let sc = self.port_finish(p);
            let speed = Speed::from_portsc_for(sc, self.proto.is_usb3(p)).ok_or(Error::Unsupported("port speed"))?;
            Ok((p, speed, 0, None, 0))
        } else {
            self.reset_hub_port(g - 1, p)
        }
    }

    fn reset_hub_port(&mut self, i: usize, p: u8) -> Result<Place, Error> {
        let mut h = self.devs[i].take().ok_or(Error::NoDevice)?;
        if h.speed.is_super() {
            // USB3 허브: 포트 상태 비트가 USB2 와 달라(전원 비트 9 = USB2 의 저속 비트) SS 순서로 리셋한다. 뒤 장치는 SuperSpeed, 번역기 없음
            let r = crate::hub3::reset_port(&mut super::Hub3Io { x: self, d: &mut h }, p);
            let r = match r {
                Ok(r) if r.ok => {
                    self.clk.wait(logic::PORT_RESET_RECOVERY_US, || false);
                    Ok((h.port, Speed::Super, hub_mod::route_string(h.route, h.tier, p), None, h.tier + 1))
                }
                Ok(_) => Err(Error::Timeout("hub3 port reset")),
                Err(e) => Err(e),
            };
            self.devs[i] = Some(h);
            return r;
        }
        let r = (|| {
            h.control_out(self, hub_mod::set_port_feature(p, hub_mod::feature::PORT_RESET))?;
            let mut st = [0u8; 4];
            let mut ps = hub_mod::parse_port_status(&st);
            for _ in 0..50 {
                self.clk.wait(10_000, || false);
                h.control_in(self, hub_mod::get_port_status(p), &mut st)?;
                ps = hub_mod::parse_port_status(&st);
                if ps.c_reset {
                    break;
                }
            }
            let _ = h.control_out(self, hub_mod::clear_port_feature(p, hub_mod::feature::C_PORT_RESET));
            let _ = h.control_out(self, hub_mod::clear_port_feature(p, hub_mod::feature::C_PORT_CONNECTION));
            if !ps.enabled {
                return Err(Error::Timeout("hub port reset"));
            }
            self.clk.wait(logic::PORT_RESET_RECOVERY_US, || false);
            let speed = match ps.speed2() {
                2 => Speed::Low,
                3 => Speed::High,
                _ => Speed::Full,
            };
            let tt = if speed == Speed::High {
                None
            } else if h.speed == Speed::High {
                Some((h.slot, p))
            } else {
                h.tt
            };
            Ok((h.port, speed, hub_mod::route_string(h.route, h.tier, p), tt, h.tier + 1))
        })();
        self.devs[i] = Some(h);
        r
    }

    /// 새 슬롯에 `d` 의 버퍼로 장치를 다시 만든다: 주소 → 장치·설정 서술자.
    fn readdress(&mut self, d: &mut Dev, slot: u8, at: Place) -> Result<(), Error> {
        let (port, speed, route, tt, tier) = at;
        let c64 = self.ctx64;
        (d.slot, d.port, d.speed, d.route, d.tt, d.tier) = (slot, port, speed, route, tt, tier);
        d.out_ctx.zero();
        d.in_ctx.zero();
        d.ep0.reset();
        let ep0_dev = d.ep0.start().0;
        self.dcbaa.write64(usize::from(slot) * 8, d.out_ctx.dev);
        let mps0 = speed.ep0_max_packet();
        put_ctx(&d.in_ctx, 0, ctx::input_control(0b11, 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(speed, port, 1, route, tt, None), c64);
        put_ctx(&d.in_ctx, 2, ctx::endpoint(EpType::Control, mps0, 0, 0, ep0_dev, 8), c64);
        self.purge_slot(slot);
        self.address_steps(d, mps0, ep0_dev)
    }

    /// 꽂힌 채 답하지 않게 된 저장장치 `m` 을 그 자리에서 다시 잡는다 (리눅스 `usb_reset_device`): 슬롯을 돌려주고, 포트를 리셋하고,
    /// 새 슬롯으로 주소·끝점·용량을 다시 만든다. 제조사·제품·블록 수·블록 크기가 그대로일 때만 `true` (다른 것이면 죽은 것으로 두어
    /// [`Self::watch_stick`] 이 다시 꽂힌 것으로 처리). 쓰기 허락은 그대로.
    pub(super) fn reset_stick(&mut self, m: &mut Msc) -> bool {
        if self.dead || m.d.slot == 0 {
            return false;
        }
        let at = self.place_of(&m.d);
        let (vid, pid, blocks, bs) = (m.d.device.vendor, m.d.device.product, m.blocks, m.block_size);
        self.disable_slot(m.d.slot);
        m.d.slot = 0;
        let r = (|| {
            let a = self.reset_place(at.0, at.1)?;
            let slot = self.command(Trb::enable_slot())?.slot_id();
            let r = self.revive(m, slot, a);
            if r.is_err() {
                self.disable_slot(slot);
                m.d.slot = 0;
            }
            r
        })();
        let same = r.is_ok() && m.d.device.vendor == vid && m.d.device.product == pid && m.blocks == blocks && m.block_size == bs;
        dnote!("stick port reset in place g{} p{}: {r:?} same={same}", at.0, at.1);
        if r.is_ok() && !same {
            self.disable_slot(m.d.slot);
            m.d.slot = 0;
        }
        if !same {
            m.dead = true;
            m.lost_at = Some(at);
        }
        same
    }

    /// 새 슬롯에 `m` 의 버퍼로 장치를 다시 만든다: 주소 → 서술자 → 저장장치 설정.
    fn revive(&mut self, m: &mut Msc, slot: u8, at: Place) -> Result<(), Error> {
        self.readdress(&mut m.d, slot, at)?;
        let info = desc::find_msc_bot(&m.d.cfg[..m.d.cfg_len]).ok_or(Error::Unsupported("not a mass storage device"))?;
        m.info = Some(info);
        (m.dci_in, m.dci_out) = (ctx::dci(info.bulk_in.addr), ctx::dci(info.bulk_out.addr));
        m.bin.as_mut().ok_or(Error::Ring)?.reset();
        m.bout.as_mut().ok_or(Error::Ring)?.reset();
        m.dead = false;
        self.msc_bring_up(m)
    }

    /// 보관해 둔 전송 알림 중 슬롯 `slot` 의 옛것을 모두 버린다.
    fn purge_slot(&mut self, slot: u8) {
        for dci in 1..32 {
            self.purge_pending(slot, dci);
        }
    }
}

impl Msc {
    /// 장치가 붙어 있고 쓸 수 있는가
    pub fn attached(&self) -> bool {
        self.d.slot != 0 && !self.dead
    }

    /// 다시 꽂힌 것이 다른 볼륨일 때: 빠질 때까지 쓰지 않는다.
    pub fn refuse(&mut self) {
        dnote!("stick refused: another volume");
        self.dead = true;
    }
}

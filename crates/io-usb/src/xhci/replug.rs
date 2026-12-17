// made in Kim.T.W. 수정일 : 2026-12-08
//! USB 메모리를 뺐다 다시 꽂기. IO 코어가 이따금(0.5 초) [`Xhci::watch_stick`] 을 부른다. 펌웨어를 부르지 않고 메모리를 새로 잡지 않는다:
//! 처음 열거 때 잡은 [`Msc`] 의 버퍼·링을 그대로 써서 슬롯·주소·끝점을 다시 만든다.
//!
//! - 빠짐: 스틱이 꽂힌 자리(루트 포트 또는 허브 포트)에 연결이 없거나 "연결 바뀜"이 섰다 → 장치를 죽은 것으로 표시하고 슬롯을 돌려준다.
//!   꽂혀 있는 동안에는 그 자리 하나만 본다.
//! - 꽂힘: **비어 있던** 자리(루트 포트나 아는 허브의 포트)에 두 번 이어 연결이 보이면 다시 잡아 본다. 저장장치가 아니면 슬롯을 돌려주고 둔다.

use super::*;

/// 지켜보는 자리 묶음 수: 루트(0) + 들고 있는 장치(허브) 칸
const GROUPS: usize = DEVS + 1;
/// 한 묶음에서 보는 포트 수
const PORTS: u8 = 32;

/// [`Xhci::watch_stick`] 이 알려 주는 일.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StickEvent {
    /// 스틱이 빠졌다
    Removed,
    /// 저장장치를 다시 잡았다. 같은 볼륨인지는 부른 쪽이 확인한다
    Attached,
    /// 새로 꽂힌 것을 잡지 못했다
    Failed(Error),
    /// 새로 꽂힌 것이 게임패드라 빈 패드 손잡이에 붙였다
    Pad,
}

/// 지켜보기 상태.
#[derive(Default)]
pub struct Replug {
    /// 비어 있던 포트(비트 = 포트 번호 - 1)
    empty: [u32; GROUPS],
    /// 지난번에 새 연결이 보인 포트(두 번 이어 보여야 잡는다)
    seen: [u32; GROUPS],
    /// 이번에 빠진 뒤 다시 잡기에 실패한 횟수
    failed: u8,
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

impl Xhci {
    /// 스틱 `m` 의 자리와 빈 자리들을 한 번 살핀다. 기다림은 다시 잡을 때만(대개 수백 ms) 있다.
    #[allow(clippy::needless_range_loop)] // 묶음 번호는 배열 자리이면서 포트를 읽는 곳
    /// `other` 는 다른 쪽 USB 메모리 손잡이(있으면): 그 자리는 건드리지 않는다(연결 바뀜 표시를 대신 지우지 않게).
    /// `pads` 는 새로 꽂힌 것이 저장장치가 아니라 게임패드일 때 붙일 손잡이들(빈 것을 쓴다).
    pub fn watch_stick(&mut self, m: &mut Msc, st: &mut Replug, other: Option<&Msc>, pads: &mut [Option<&mut Pad>]) -> Option<StickEvent> {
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
        // 비어 있던 자리에 새로 꽂힌 것이 있는지 본다
        for g in 0..GROUPS {
            for p in 1..=self.group_ports(g) {
                let bit = 1u32 << (p - 1);
                if taken == Some((g, p)) {
                    continue;
                }
                let Some(l) = self.look(g, p) else { break };
                if !l.connected {
                    st.empty[g] |= bit;
                    st.seen[g] &= !bit;
                    st.failed = 0; // 자리가 비면 다음 장치는 처음부터 다시 해 본다
                    continue;
                }
                if st.empty[g] & bit == 0 {
                    continue; // 원래부터 꽂혀 있던 장치
                }
                if st.seen[g] & bit == 0 {
                    st.seen[g] |= bit; // 접점이 안정되게 다음 번까지 기다린다
                    continue;
                }
                st.seen[g] &= !bit;
                st.empty[g] &= !bit; // 한 번만 해 본다(다시 빠지면 또 해 본다)
                let r = self.attach_stick(m, g, p, pads);
                dnote!("stick attach g{g} p{p} {r:?} {:04X}:{:04X} blocks={}", m.d.device.vendor, m.d.device.product, m.blocks);
                return Some(match r {
                    Ok(false) => StickEvent::Attached,
                    Ok(true) => StickEvent::Pad,
                    Err(e) => {
                        // 저장장치가 아니면(마우스 등) 두고, 그 밖의 실패는 몇 번 더 해 본다
                        st.failed = st.failed.saturating_add(1);
                        if st.failed < TRIES && !matches!(e, Error::Unsupported(_)) {
                            st.empty[g] |= bit;
                        }
                        StickEvent::Failed(e)
                    }
                });
            }
        }
        None
    }

    /// 패드가 빠졌는지 본다. 빠졌으면 슬롯을 돌려주고 그 자리를 `st` 에 빈 자리로 적어 둔 뒤 `true`.
    pub fn watch_pad(&mut self, pad: &mut Pad, st: &mut Replug) -> bool {
        if self.dead || !pad.attached() {
            return false;
        }
        let Some(at) = pad.pipe.d.as_ref().map(|d| self.place_of(d)) else { return false };
        let Some(l) = self.look(at.0, at.1) else { return false };
        if l.connected && !l.changed {
            return false;
        }
        dnote!("pad removed g{} p{} slot={}", at.0, at.1, pad.pipe.slot);
        self.disable_slot(pad.pipe.slot);
        pad.pipe.slot = 0;
        if let Some(d) = pad.pipe.d.as_mut() {
            d.slot = 0;
        }
        st.empty[at.0] |= 1 << (at.1 - 1);
        true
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
        let i = self.devs.iter().position(|h| h.as_ref().is_some_and(|h| h.port == d.port && h.tier == d.tier - 1 && h.route == route))?;
        Some((i, port))
    }

    fn look_root(&mut self, p: u8) -> Option<Look> {
        let sc = self.portsc(p);
        if sc == u32::MAX {
            return None;
        }
        let changed = sc & PORTSC_CSC != 0;
        if changed {
            self.set_portsc(p, (sc & PORTSC_KEEP) | PORTSC_CSC);
        }
        Some(Look { connected: sc & PORTSC_CCS != 0, changed })
    }

    /// 칸 `i` 의 장치가 허브면 포트 수(아니면 0).
    fn hub_port_count(&self, i: usize) -> u8 {
        self.devs[i].as_ref().map_or(0, |h| h.hub_ports.min(15))
    }

    /// 칸 `i` 허브의 포트 상태(허브가 답하지 않으면 `None`). 연결 바뀜 표시는 지운다.
    fn look_hub(&mut self, i: usize, port: u8) -> Option<Look> {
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

    /// 묶음 `g`(0 = 루트)의 포트 `p` 를 리셋하고 거기 붙은 저장장치를 `m` 에 잡는다(`Ok(false)`).
    /// 저장장치가 아니고 게임패드면 `pads` 의 빈 손잡이에 붙인다(`Ok(true)`). 실패하면 슬롯을 돌려주고 `m` 은 빈 상태로 남는다.
    fn attach_stick(&mut self, m: &mut Msc, g: usize, p: u8, pads: &mut [Option<&mut Pad>]) -> Result<bool, Error> {
        let (port, speed, route, tt, tier) = if g == 0 {
            if !self.port_reset(p, false) {
                return Err(Error::Timeout("port reset"));
            }
            let sc = self.port_finish(p);
            let speed = Speed::from_portsc_for(sc, self.proto.is_usb3(p)).ok_or(Error::Unsupported("port speed"))?;
            (p, speed, 0, None, 0)
        } else {
            self.reset_hub_port(g - 1, p)?
        };
        let slot = self.command(Trb::enable_slot())?.slot_id();
        let r = self.revive(m, slot, port, speed, route, tt, tier);
        if let Err(Error::Unsupported(_)) = r
            && let Some(pad) = pads.iter_mut().flatten().find(|p| !p.attached())
            && self.adopt_pad(&mut m.d, pad).is_ok()
        {
            m.d.slot = 0;
            return Ok(true);
        }
        if r.is_err() {
            m.dead = true;
            self.disable_slot(slot);
            m.d.slot = 0;
        }
        r.map(|()| false)
    }

    #[allow(clippy::type_complexity)]
    fn reset_hub_port(&mut self, i: usize, p: u8) -> Result<(u8, Speed, u32, Option<(u8, u8)>, u8), Error> {
        let mut h = self.devs[i].take().ok_or(Error::NoDevice)?;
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

    /// 새 슬롯에 `m` 의 버퍼로 장치를 다시 만든다: 주소 → 서술자 → 저장장치 설정.
    #[allow(clippy::too_many_arguments)]
    fn revive(&mut self, m: &mut Msc, slot: u8, port: u8, speed: Speed, route: u32, tt: Option<(u8, u8)>, tier: u8) -> Result<(), Error> {
        let c64 = self.ctx64;
        let d = &mut m.d;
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
        self.address_steps(&mut m.d, mps0, ep0_dev)?;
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

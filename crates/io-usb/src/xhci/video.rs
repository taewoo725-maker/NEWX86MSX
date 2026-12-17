// made in Kim.T.W. 수정일 : 2026-12-08
//! USB 카메라(UVC) 받기 — 등시성 IN 끝점. 서술자·협상·한 장 맞추기는 `usb_host::uvc`, TD 는 `usb_host::isoch::InStream`.
//!
//! 흐름: 열거 때 `setup_camera`(설정 선택·링·버퍼 잡기, 카메라는 꺼 둠) → [`UsbCamera::start`](협상 → 대체 설정 → 끝점)
//! → [`UsbCamera::service`](도착한 만큼 처리, 기다리지 않음) → [`UsbCamera::stop`]. start·service·stop 은 펌웨어를 부르지 않는다(IO 코어).
//!
//! 영상 알림은 많아서 다른 장치의 알림 자리를 밀어내지 않게 따로 담는다([`Xhci::video_ep`]).

use super::audio::DmaPackets;
// 시험판: 진단 매크로(`dnote!`)가 부르는 함수
use super::{Dev, DmaTrbs, EpAdapter, Error, RING_PAGES, Xhci, put_ctx};
use hal::BspToken;
use usb_host::ctx::{self, EpType, IsochEpCtx};
use usb_host::desc;
use usb_host::isoch::{self, InEvent, InStream, IsoCfg, PacketBufs};
use usb_host::ring::ProducerRing;
use usb_host::trb::Trb;
use usb_host::uvc::{self, Assembler};
use usb_host::xhci_logic as logic;

/// 링에 걸어 둘 시간(µs)과 가득 찬 패킷만 이어질 때의 알림 간격
const DEPTH_US: u32 = 16_000;
const IOC_US: u32 = 2_000;
/// 패킷 버퍼 한 칸 (고속 3 × 1024)
const SLOT: usize = isoch::MAX_PAYLOAD;

/// 받은 것 세기 (시험판 기록·창의 "초당 몇 장")
#[derive(Debug, Clone, Copy, Default)]
pub struct CameraStats {
    pub frames: u32,
    pub dropped: u32,
    pub packets: u32,
    pub missed: u32,
}

/// 붙인 USB 카메라.
pub struct UsbCamera {
    d: Dev,
    info: uvc::Camera,
    mem: Option<DmaTrbs>,
    stream: Option<InStream<DmaTrbs>>,
    bufs: DmaPackets,
    dci: usize,
    asm: Assembler,
    stats: CameraStats,
    /// 지난번에 본 알림 버린 수
    lost_seen: u32,
}

impl Xhci {
    /// 카메라면 설정을 고르고 받을 버퍼를 잡아 둔다. 쓸 수 없는 모양이면 장치를 그대로 돌려준다.
    #[allow(clippy::result_large_err)] // 못 쓰는 장치는 버퍼째 돌려줘야 한다(부팅 때 한 번)
    pub(super) fn setup_camera(&mut self, t: &BspToken, mut d: Dev) -> Result<UsbCamera, Dev> {
        let mut cfg = [0u8; 8192];
        let n = self.read_big_config(t, &mut d, &mut cfg);
        let Some(info) = uvc::find(&cfg[..n]) else {
            dnote!("camera: no 320x240 YUY2 isochronous stream");
            return Err(d);
        };
        if d.control_out(self, desc::set_configuration(info.config_value)).is_err() {
            return Err(d);
        }
        let pci = self.pci;
        let Some(mem) = pci.dma_alloc(t, RING_PAGES) else { return Err(d) };
        let Ok(bufs) = DmaPackets::alloc(self, t, SLOT, isoch::MAX_TDS + 1) else {
            mem.free(t);
            return Err(d);
        };
        dnote!("camera ready: format {} frame {} alts {}", info.format, info.frame, info.n_alts);
        Ok(UsbCamera { d, info, mem: Some(DmaTrbs(mem)), stream: None, bufs, dci: 0, asm: Assembler::default(), stats: CameraStats::default(), lost_seen: 0 })
    }
}

impl UsbCamera {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    pub fn running(&self) -> bool {
        self.stream.is_some()
    }

    pub fn stats(&self) -> CameraStats {
        CameraStats { dropped: self.asm.dropped, ..self.stats }
    }

    /// 켜기: 협상 → 대체 설정 → 등시성 끝점 → 링 채우기.
    pub fn start(&mut self, x: &mut Xhci) -> Result<(), Error> {
        if self.running() {
            return Ok(());
        }
        let len = self.info.probe_len();
        let first = self.info.probe_data();
        self.d.control_out_data(x, uvc::set_probe(&self.info), &first[..len])?;
        let mut agreed = [0u8; 48];
        self.d.control_in(x, uvc::get_probe(&self.info), &mut agreed[..len])?;
        self.d.control_out_data(x, uvc::set_commit(&self.info), &agreed[..len])?;
        let need = uvc::max_payload(&agreed[..len]);
        let a = self.info.alt_for(need).ok_or(Error::Unsupported("camera: no alternate setting"))?;
        dnote!("camera probe: payload {need} -> alt {} {}x{} interval {}", a.alt, a.per, a.packet, a.interval);
        self.d.control_out(x, desc::set_interface(self.info.iface, a.alt))?;
        let mem = self.mem.take().ok_or(Error::Ring)?;
        let ring_dev = mem.0.dev;
        let c64 = x.ctx64;
        let dci = ctx::dci(a.ep);
        let interval = ctx::isoch_interval(self.d.speed, a.interval);
        let burst = a.per.saturating_sub(1);
        let payload = a.payload() as u16;
        let d = &self.d;
        d.in_ctx.zero();
        let ep = IsochEpCtx { ty: EpType::IsochIn, max_packet: a.packet, max_burst: burst, mult: 0, interval, max_esit: payload };
        put_ctx(&d.in_ctx, 1 + dci, ctx::endpoint_isoch(ep, ring_dev, payload), c64);
        put_ctx(&d.in_ctx, 0, ctx::input_control(1 | (1 << dci), 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, dci as u8, d.route, d.tt, None), c64);
        if let Err(e) = x.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot)) {
            dnote!("camera configure endpoint failed {e:?} (bandwidth?)");
            self.mem = Some(mem);
            let _ = self.d.control_out(x, desc::set_interface(self.info.iface, 0));
            return Err(e);
        }
        let cfg = IsoCfg::new(a.packet, burst, 0, interval, DEPTH_US, IOC_US);
        let ring = ProducerRing::new(mem, ring_dev).map_err(|_| Error::Ring)?;
        let mut s = InStream::new(ring, cfg, usize::from(payload)).with_short_events();
        self.dci = dci;
        x.purge_pending(self.d.slot, dci);
        x.video_open(self.d.slot, dci);
        self.asm.reset();
        self.stats = CameraStats::default();
        self.lost_seen = 0;
        if s.fill(&mut self.bufs) > 0 {
            x.db.write32(usize::from(self.d.slot) * 4, dci as u32);
        }
        self.stream = Some(s);
        Ok(())
    }

    /// 도착한 패킷을 처리한다. 한 장이 다 모일 때마다 `on_frame(YUY2)`. 기다리지 않는다. `frame` = 모으는 자리([`uvc::FRAME_BYTES`]).
    pub fn service(&mut self, x: &mut Xhci, frame: &mut [u8], on_frame: &mut dyn FnMut(&[u8])) {
        let Some(s) = self.stream.as_mut() else { return };
        x.pump();
        let (bufs, asm, stats) = (&self.bufs, &mut self.asm, &mut self.stats);
        if x.video_lost() != self.lost_seen {
            self.lost_seen = x.video_lost();
            asm.lost();
        }
        let mut pkt = [0u8; SLOT];
        let mut stopped = false;
        while let Some(e) = x.video_event() {
            let r = s.on_event_each(&e, &mut |slot, len| match len {
                Some(n) if n > 0 => {
                    let n = n.min(SLOT);
                    // 머리만 온 빈 패킷은 앞 12 바이트면 된다
                    bufs.read(slot, &mut pkt[..n]);
                    stats.packets = stats.packets.wrapping_add(1);
                    if asm.push(&pkt[..n], frame) {
                        stats.frames = stats.frames.wrapping_add(1);
                        on_frame(frame);
                    }
                }
                Some(_) => {}
                None => {
                    stats.missed = stats.missed.wrapping_add(1);
                    asm.lost();
                }
            });
            stopped |= r == InEvent::Stopped;
        }
        if stopped {
            let (ptr, cycle) = s.enqueue_state();
            park(x, &self.d, self.dci, ptr, cycle);
            s.discard_all();
        }
        if s.fill(&mut self.bufs) > 0 {
            x.db.write32(usize::from(self.d.slot) * 4, self.dci as u32);
        }
    }

    /// 끄기: 끝점을 세우고 빼서 대역폭을 돌려준 뒤 대체 설정 0 (카메라 불이 꺼진다).
    pub fn stop(&mut self, x: &mut Xhci) {
        let Some(s) = self.stream.take() else { return };
        let (ptr, cycle) = s.enqueue_state();
        park(x, &self.d, self.dci, ptr, cycle);
        x.video_open(0, 0);
        self.mem = Some(s.into_mem());
        let c64 = x.ctx64;
        let d = &self.d;
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(1, 1 << self.dci), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, 1, d.route, d.tt, None), c64);
        let r = x.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot));
        let a = self.d.control_out(x, desc::set_interface(self.info.iface, 0));
        dnote!("camera stopped drop={r:?} alt0={a:?}");
    }

    /// 버퍼를 돌려준다(컨트롤러를 멈춘 뒤, 또는 [`Self::stop`] 뒤).
    pub fn free(self, t: &BspToken) {
        let Self { d, mem, stream, bufs, .. } = self;
        d.free(t);
        if let Some(m) = stream.map(InStream::into_mem).or(mem) {
            m.0.free(t);
        }
        bufs.free(t);
    }
}

/// 끝점 `dci` 를 Stopped 로 하고 읽을 자리를 `(ptr, cycle)` 로.
fn park(x: &mut Xhci, d: &Dev, dci: usize, ptr: u64, cycle: bool) {
    let c64 = x.ctx64;
    logic::recover_ep(&mut EpAdapter { x: &mut *x, slot: d.slot, dci: dci as u8, ptr, cycle, oc: Some(&d.out_ctx), c64 });
    x.purge_pending(d.slot, dci);
}

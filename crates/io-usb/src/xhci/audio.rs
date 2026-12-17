// made in Kim.T.W. 수정일 : 2026-12-08
//! USB 오디오(UAC1·UAC2) 재생 — 등시성 OUT 끝점(+ 피드백 IN)을 xHCI 에 올린다. 계산(서술자·요청·TD·형식 변환)은
//! `usb_host::uac`·`usb_host::isoch`, 여기는 하드웨어(문맥·도어벨·DMA) 쪽만. 설계는 `docs\사운드_USB오디오_20261128.md`.
//!
//! 흐름: [`Xhci::enumerate`](열거 — [`Xhci::enable_audio`] 로 켰을 때만) → `setup_audio`(설정 → 협상 → 링·버퍼 잡기, 메인 코어)
//! → [`UsbAudio::start`](표본율·대체 설정 → Configure Endpoint) → [`UsbAudio::service`](이벤트 처리 → 셸 링에서 TD 채우기 → 도어벨)
//! → [`UsbAudio::stop`](Stop Endpoint → 끝점 빼기 → 대체 설정 0) → [`UsbAudio::free`].
//! `start`·`service`·`stop`·`set_mute` 는 펌웨어를 부르지 않으므로(MMIO·DMA 만) 예약 코어에서 불러도 된다(`Msc::read` 와 같음).
//!
//! 셸의 `AudioOut` 과 같은 뜻: 링(48 kHz·16비트·스테레오 i16) = `service` 에 넘기는 `src`, 재생 위치 = [`UsbAudio::raw_pos`]
//! (바이트, HDA LPIB 와 같은 뜻), 돌고 있나 = [`UsbAudio::running`], 다시 열기 = [`UsbAudio::reopen`], 디지털 아님.

// 시험판: 진단 매크로(`dnote!`)가 부르는 함수
use super::{Dev, DmaTrbs, EpAdapter, Error, RING_PAGES, Xhci, put_ctx};
use hal::BspToken;
use hal::uefi::bus::DmaBuf;
use usb_host::ctx::{self, EpType, IsochEpCtx, Speed};
use usb_host::desc;
use usb_host::isoch::{self, InEvent, InStream, IsoCfg, OutEvent, OutStats, OutStream, PacketBufs, Pcm};
use usb_host::ring::ProducerRing;
use usb_host::trb::Trb;
use usb_host::uac::{self, AudioFn, Plan};
use usb_host::xhci_logic as logic;

/// 링에 미리 올려 둘 소리(µs) — 셸 `Writer` 의 목표 지연(33 ms)보다 넉넉히 작게
const DEPTH_US: u32 = 8_000;
/// 완료 알림 간격(µs) — 재생 위치가 이만큼씩 나아간다
const IOC_US: u32 = 2_000;
/// [`UsbAudio::set_queue_us`] 로 늘릴 수 있는 깊이 상한(µs) — 패킷 버퍼는 이만큼 잡아 둔다
const MAX_DEPTH_US: u32 = 32_000;

/// 패킷 버퍼 칸들(한 DMA 버퍼 안, 칸마다 64 KiB 경계를 넘지 않게).
pub(super) struct DmaPackets {
    buf: DmaBuf,
    slot: usize,
    count: usize,
    offs: [u32; isoch::MAX_TDS + 1],
}

impl DmaPackets {
    /// `count` 칸 × `slot` 바이트. 64 KiB 경계를 건너뛸 여유를 둔다.
    pub(super) fn alloc(x: &Xhci, t: &BspToken, slot: usize, count: usize) -> Result<Self, Error> {
        let count = count.min(isoch::MAX_TDS + 1);
        let bytes = slot * count + slot * (slot * count / 65536 + 1);
        let pages = bytes.div_ceil(4096).max(1);
        let buf = x.pci.dma_alloc(t, pages).ok_or(Error::Alloc)?;
        let mut offs = [0u32; isoch::MAX_TDS + 1];
        let mut o = 0usize;
        for v in offs.iter_mut().take(count) {
            if !isoch::fits_64k(buf.dev_at(o), slot) {
                o = ((buf.dev_at(o) | 0xffff) + 1 - buf.dev) as usize;
            }
            if o + slot > buf.len() {
                buf.free(t);
                return Err(Error::Alloc);
            }
            *v = o as u32;
            o += slot;
        }
        Ok(Self { buf, slot, count, offs })
    }

    pub(super) fn free(self, t: &BspToken) {
        self.buf.free(t);
    }
}

impl PacketBufs for DmaPackets {
    fn count(&self) -> usize {
        self.count
    }
    fn dev(&self, i: usize) -> u64 {
        self.buf.dev_at(self.offs[i] as usize)
    }
    fn write(&mut self, i: usize, data: &[u8]) {
        self.buf.write_bytes(self.offs[i] as usize, &data[..data.len().min(self.slot)]);
    }
    fn read(&self, i: usize, out: &mut [u8]) {
        let n = out.len().min(self.slot);
        self.buf.read_bytes(self.offs[i] as usize, &mut out[..n]);
    }
}

/// `usb_host::uac::Control` 를 장치의 EP0 로.
struct Ep0<'a> {
    d: &'a mut Dev,
    x: &'a mut Xhci,
}

fn code_of(e: Error) -> u8 {
    match e {
        Error::Transfer(c) => c,
        _ => 0xFF,
    }
}

impl uac::Control for Ep0<'_> {
    fn out(&mut self, setup: desc::Setup, data: &[u8]) -> Result<(), u8> {
        if data.is_empty() { self.d.control_out(self.x, setup) } else { self.d.control_out_data(self.x, setup, data) }.map_err(code_of)
    }
    fn inp(&mut self, setup: desc::Setup, buf: &mut [u8]) -> Result<(), u8> {
        self.d.control_in(self.x, setup, buf).map_err(code_of)
    }
}

/// 붙인 USB 오디오 장치(재생).
pub struct UsbAudio {
    d: Dev,
    /// 서술자에서 읽은 오디오 기능
    pub func: AudioFn,
    /// 협상 결과(대체 설정·클록·음 끄기 단위)
    pub plan: Plan,
    dci: usize,
    fb_dci: Option<usize>,
    cfg: IsoCfg,
    fb_cfg: Option<IsoCfg>,
    out_mem: Option<DmaTrbs>,
    out: Option<OutStream<DmaTrbs>>,
    bufs: DmaPackets,
    fb_mem: Option<DmaTrbs>,
    fb: Option<InStream<DmaTrbs>>,
    fb_bufs: Option<DmaPackets>,
    pcm: Pcm,
    ring_frames: usize,
    running: bool,
    muted: bool,
    hw_mute: bool,
    high_speed: bool,
    /// 끝점을 되살린 횟수
    pub recoveries: u32,
}

impl Xhci {
    /// USB 오디오(재생)를 열거 때 붙일지. 기본은 끔 — 셸이 USB 오디오를 쓰기 전까지 열거 결과(지원 안 함 수 등)가 바뀌지 않게.
    pub fn enable_audio(&mut self, on: bool) {
        self.audio_ok = on;
    }

    /// 열거 중 오디오 장치를 붙일 차례인가(`probe` 가 묻는다).
    pub(super) fn wants_audio(&self, cfg: &[u8]) -> bool {
        self.audio_ok && uac::parse(cfg).is_some()
    }

    /// USB 오디오: 설정 → 협상(UAC2 는 클록 RANGE) → 링·패킷 버퍼 잡기. 끝점은 [`UsbAudio::start`] 에서 켠다.
    pub(super) fn setup_audio(&mut self, t: &BspToken, mut d: Dev) -> Result<UsbAudio, Error> {
        let cfg_bytes = d.cfg;
        let cfg_bytes = &cfg_bytes[..d.cfg_len];
        let Some(func) = uac::find_audio(cfg_bytes) else {
            let skipped = uac::parse(cfg_bytes).map_or(0, |f| f.skipped);
            dnote!("uac unsupported {:04X}:{:04X}: no playback PCM Type I stream (skipped alts={skipped})", d.device.vendor, d.device.product);
            return Err(Error::Unsupported("USB audio without playback PCM stream"));
        };
        if d.speed == Speed::Low {
            dnote!("uac unsupported: low-speed device");
            return Err(Error::Unsupported("low-speed USB audio"));
        }
        d.control_out(self, desc::set_configuration(func.config_value))?;
        let plan = uac::plan(&func, &mut Ep0 { d: &mut d, x: &mut *self }).ok_or(Error::Unsupported("USB audio: no usable alternate setting"))?;
        let a = *func.alt(&plan.choice);
        let pcm = func.pcm(&plan.choice);
        let high_speed = !matches!(d.speed, Speed::Full | Speed::Low);
        let cfg = IsoCfg::new(a.max_packet, a.burst, a.mult, ctx::isoch_interval(d.speed, a.interval), DEPTH_US, IOC_US);
        let pci = self.pci;
        let out_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        let max_depth = IsoCfg::new(a.max_packet, a.burst, a.mult, ctx::isoch_interval(d.speed, a.interval), MAX_DEPTH_US, IOC_US).depth;
        let bufs = DmaPackets::alloc(self, t, cfg.max_payload(), max_depth + 1)?;
        let (mut fb_cfg, mut fb_mem, mut fb_bufs, mut fb_dci) = (None, None, None, None);
        if let Some(fb) = a.fb {
            let ival = ctx::isoch_interval(d.speed, fb.interval);
            let e = isoch::esit_us(ival);
            let c = IsoCfg::new(fb.max_packet, 0, 0, ival, 8 * e, 4 * e);
            fb_bufs = Some(DmaPackets::alloc(self, t, usize::from(fb.max_packet).max(4), c.depth + 1)?);
            fb_mem = Some(DmaTrbs(pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?));
            fb_cfg = Some(c);
            fb_dci = Some(ctx::dci(fb.addr));
        }
        // 진단 한 줄은 96 바이트까지라 나눠 남긴다
        dnote!(
            "uac {:04X}:{:04X} v{} alt {}/{} ep={:02X} mps={} b={} ival={} sync={} fb={:?}",
            d.device.vendor,
            d.device.product,
            if func.version == uac::Version::V2 { 2 } else { 1 },
            a.iface,
            a.alt,
            a.ep,
            a.max_packet,
            a.burst,
            a.interval,
            a.sync,
            a.fb.map(|f| f.addr)
        );
        dnote!("uac pcm {}Hz ch={} sub={} bits={} exact={} ratio={}/48000 clk={:?} mute={:?}", pcm.rate, pcm.channels, pcm.subslot, pcm.bits, plan.choice.exact, pcm.rate, plan.clock, plan.mute);
        Ok(UsbAudio {
            dci: ctx::dci(a.ep),
            fb_dci,
            cfg,
            fb_cfg,
            out_mem: Some(DmaTrbs(out_buf)),
            out: None,
            bufs,
            fb_mem,
            fb: None,
            fb_bufs,
            pcm,
            ring_frames: 0,
            running: false,
            muted: false,
            hw_mute: false,
            high_speed,
            recoveries: 0,
            d,
            func,
            plan,
        })
    }
}

impl UsbAudio {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    /// 장치 쪽 형식(표본율이 48 kHz 가 아니면 변환해서 보낸다).
    pub fn pcm(&self) -> Pcm {
        self.pcm
    }

    /// 48 kHz·16비트·2채널 그대로 보내는가.
    pub fn exact(&self) -> bool {
        self.plan.choice.exact && self.pcm.rate == 48_000
    }

    pub fn stats(&self) -> OutStats {
        self.out.as_ref().map_or_else(OutStats::default, |o| o.stats)
    }

    /// 링에 미리 올릴 소리(`depth_us`, 기본 8 ms, 최대 32 ms)와 완료 알림 간격(`ioc_us`, 기본 2 ms). 멈춘 동안에만(다음 `start` 부터).
    /// `service` 를 프레임마다(16.7 ms)만 부를 수 있으면 깊이를 그보다 길게(예: 24 ms) — 셸 `Writer` 목표 지연(33 ms)보다는 짧게.
    pub fn set_queue_us(&mut self, depth_us: u32, ioc_us: u32) -> bool {
        if self.running {
            return false;
        }
        let a = *self.func.alt(&self.plan.choice);
        self.cfg = IsoCfg::new(a.max_packet, a.burst, a.mult, ctx::isoch_interval(self.d.speed, a.interval), depth_us.min(MAX_DEPTH_US), ioc_us);
        true
    }

    /// 스트림이 돌고 있는가.
    pub fn running(&self) -> bool {
        self.running
    }

    /// 셸 링 안의 재생 위치(바이트, 스테레오 16비트 프레임 × 4) — HDA 의 LPIB 와 같은 뜻.
    pub fn raw_pos(&self) -> u32 {
        self.out.as_ref().map_or(0, |o| o.raw_pos(self.ring_frames))
    }

    /// 스트림 시작: 표본율·대체 설정(`uac::start`) → 등시성 끝점 문맥 → Configure Endpoint. TD 는 첫 [`Self::service`] 에서 채운다.
    pub fn start(&mut self, x: &mut Xhci) -> Result<(), Error> {
        if self.running {
            return Ok(());
        }
        let (Some(out_mem), true) = (self.out_mem.take(), self.out.is_none()) else { return Err(Error::Ring) };
        let rate = match uac::start(&self.func, &self.plan, &mut Ep0 { d: &mut self.d, x: &mut *x }) {
            Ok(r) => r,
            Err(c) => {
                self.out_mem = Some(out_mem);
                return Err(Error::Transfer(c));
            }
        };
        if rate != self.pcm.rate {
            dnote!("uac device runs at {rate}Hz (asked {})", self.pcm.rate);
            self.pcm.rate = rate;
        }
        let a = *self.func.alt(&self.plan.choice);
        let c64 = x.ctx64;
        let (d, dci) = (&mut self.d, self.dci);
        let out_dev = out_mem.0.dev;
        let mut flags = 1u32 | (1 << dci);
        let mut max_dci = dci;
        d.in_ctx.zero();
        let max_esit = self.cfg.max_payload() as u16;
        let ep = IsochEpCtx { ty: EpType::IsochOut, max_packet: a.max_packet, max_burst: a.burst, mult: a.mult, interval: ctx::isoch_interval(d.speed, a.interval), max_esit };
        put_ctx(&d.in_ctx, 1 + dci, ctx::endpoint_isoch(ep, out_dev, max_esit), c64);
        let mut fb_ring = None;
        if let (Some(fdci), Some(fb), Some(fcfg), Some(mem)) = (self.fb_dci, a.fb, self.fb_cfg, self.fb_mem.take()) {
            flags |= 1 << fdci;
            max_dci = max_dci.max(fdci);
            let ival = ctx::isoch_interval(d.speed, fb.interval);
            let e = IsochEpCtx { ty: EpType::IsochIn, max_packet: fb.max_packet, max_burst: 0, mult: 0, interval: ival, max_esit: fb.max_packet };
            put_ctx(&d.in_ctx, 1 + fdci, ctx::endpoint_isoch(e, mem.0.dev, fb.max_packet), c64);
            fb_ring = Some((mem, fcfg));
        }
        put_ctx(&d.in_ctx, 0, ctx::input_control(flags, 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, max_dci as u8, d.route, d.tt, None), c64);
        if let Err(e) = x.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot)) {
            dnote!("uac configure endpoint failed {e:?} (bandwidth?)");
            self.out_mem = Some(out_mem);
            if let Some((m, _)) = fb_ring {
                self.fb_mem = Some(m);
            }
            let _ = uac::stop(&self.func, &self.plan, &mut Ep0 { d: &mut self.d, x: &mut *x });
            return Err(e);
        }
        let ring = ProducerRing::new(out_mem, out_dev).map_err(|_| Error::Ring)?;
        let mut out = OutStream::new(ring, self.cfg, self.pcm);
        out.set_mute(self.muted && !self.hw_mute);
        self.out = Some(out);
        if let Some((mem, fcfg)) = fb_ring {
            let dev = mem.0.dev;
            let len = if self.high_speed { 4 } else { 3 };
            self.fb = Some(InStream::new(ProducerRing::new(mem, dev).map_err(|_| Error::Ring)?, fcfg, len));
        }
        x.purge_pending(self.d.slot, self.dci);
        if let Some(f) = self.fb_dci {
            x.purge_pending(self.d.slot, f);
        }
        self.running = true;
        dnote!("uac started {}Hz depth={} ioc={} fb={}", self.pcm.rate, self.cfg.depth, self.cfg.ioc_every, self.fb.is_some());
        Ok(())
    }

    /// 끝점 `dci` 를 Stopped 로 하고 읽을 자리를 `(ptr, cycle)` 로(xhci_logic::recover_ep).
    fn park(x: &mut Xhci, d: &Dev, dci: usize, ptr: u64, cycle: bool) -> bool {
        let c64 = x.ctx64;
        let ok = logic::recover_ep(&mut EpAdapter { x: &mut *x, slot: d.slot, dci: dci as u8, ptr, cycle, oc: Some(&d.out_ctx), c64 });
        x.purge_pending(d.slot, dci);
        ok
    }

    /// 이벤트를 처리하고 셸 링 `src`(48 kHz 스테레오 i16, 프레임 수 = `src.len() / 2`)에서 TD 를 채운다. 기다리지 않는다.
    /// 프레임마다(또는 그보다 자주) 부른다. 처리한 이벤트 수를 돌려준다.
    pub fn service(&mut self, x: &mut Xhci, src: &[i16]) -> usize {
        self.ring_frames = src.len() / 2;
        if !self.running {
            return 0;
        }
        x.pump();
        let slot = self.d.slot;
        let mut n = 0;
        let mut recover = false;
        if let Some(out) = self.out.as_mut() {
            while let Some(e) = x.take_pending(slot, self.dci) {
                n += 1;
                match out.on_event(&e) {
                    OutEvent::Error { code, recover: r } => {
                        x.note_err(1, slot, self.dci, code);
                        recover |= r;
                    }
                    OutEvent::Stopped => recover = true,
                    _ => {}
                }
            }
        }
        if recover && let Some(out) = self.out.as_mut() {
            let (ptr, cycle) = out.enqueue_state();
            let ok = Self::park(x, &self.d, self.dci, ptr, cycle);
            out.discard_all();
            self.recoveries += 1;
            dnote!("uac out ep recovered ok={ok} n={}", self.recoveries);
        }
        // 피드백
        if let (Some(fb), Some(fdci), Some(fbufs)) = (self.fb.as_mut(), self.fb_dci, self.fb_bufs.as_mut()) {
            let mut stopped = false;
            while let Some(e) = x.take_pending(slot, fdci) {
                n += 1;
                match fb.on_event(&e) {
                    InEvent::Data { slot: s, len } if len >= 3 => {
                        let mut v = [0u8; 4];
                        fbufs.read(s, &mut v[..len.min(4)]);
                        if let Some(out) = self.out.as_mut() {
                            out.pacer.feedback(&v[..len.min(4)], self.high_speed);
                        }
                    }
                    InEvent::Stopped => stopped = true,
                    _ => {}
                }
            }
            if stopped {
                let (ptr, cycle) = fb.enqueue_state();
                Self::park(x, &self.d, fdci, ptr, cycle);
                fb.discard_all();
            }
            if fb.fill(fbufs) > 0 {
                x.db.write32(usize::from(slot) * 4, fdci as u32);
            }
        }
        if let Some(out) = self.out.as_mut()
            && out.fill(src, &mut self.bufs) > 0
        {
            x.db.write32(usize::from(slot) * 4, self.dci as u32);
        }
        n
    }

    /// 음 끄기·켜기: 기능 단위가 있으면 장치에, 없으면 0 을 보낸다.
    pub fn set_mute(&mut self, x: &mut Xhci, on: bool) {
        self.muted = on;
        self.hw_mute = uac::mute(&self.func, &self.plan, on, &mut Ep0 { d: &mut self.d, x: &mut *x });
        if let Some(o) = self.out.as_mut() {
            o.set_mute(on && !self.hw_mute);
        }
    }

    /// 스트림 멈춤: 끝점을 세우고(Stop Endpoint) 끝점을 빼서(Configure Endpoint, Drop) 대역폭을 돌려준 뒤 대체 설정 0.
    pub fn stop(&mut self, x: &mut Xhci) {
        if !self.running {
            return;
        }
        self.running = false;
        let mut drop = 0u32;
        if let Some(out) = self.out.take() {
            let (ptr, cycle) = out.enqueue_state();
            Self::park(x, &self.d, self.dci, ptr, cycle);
            drop |= 1 << self.dci;
            self.out_mem = Some(out.into_mem());
        }
        if let (Some(fb), Some(fdci)) = (self.fb.take(), self.fb_dci) {
            let (ptr, cycle) = fb.enqueue_state();
            Self::park(x, &self.d, fdci, ptr, cycle);
            drop |= 1 << fdci;
            self.fb_mem = Some(fb.into_mem());
        }
        let c64 = x.ctx64;
        let d = &self.d;
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(1, drop), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, 1, d.route, d.tt, None), c64);
        let r = x.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot));
        let s = uac::stop(&self.func, &self.plan, &mut Ep0 { d: &mut self.d, x: &mut *x });
        dnote!("uac stopped drop={r:?} alt0={s:?}");
    }

    /// 다시 열기(위치가 멈췄을 때): 멈춤 → 시작.
    pub fn reopen(&mut self, x: &mut Xhci) -> bool {
        self.stop(x);
        self.start(x).is_ok()
    }

    /// 버퍼를 돌려준다(컨트롤러를 멈춘 뒤, 또는 [`Self::stop`] 뒤).
    pub fn free(self, t: &BspToken) {
        let Self { d, out_mem, out, bufs, fb_mem, fb, fb_bufs, .. } = self;
        d.free(t);
        if let Some(m) = out.map(OutStream::into_mem).or(out_mem) {
            m.0.free(t);
        }
        bufs.buf.free(t);
        if let Some(m) = fb.map(InStream::into_mem).or(fb_mem) {
            m.0.free(t);
        }
        if let Some(b) = fb_bufs {
            b.buf.free(t);
        }
    }
}

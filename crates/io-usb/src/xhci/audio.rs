// made in Kim.T.W. 수정일 : 2026-12-19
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
use super::super::audioblk::{self, CtlBridge, MsClock};
use drvabi::sound::BlockResult;
use drvabi::usbsound::{UsbDevInfo, UsbSoundHook, UsbSoundPlan};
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

impl MsClock for Ep0<'_> {
    fn ms(&mut self) -> u32 {
        (self.x.now_us() / 1000) as u32
    }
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

/// 블록 묶음과 그 계획 (블록 계획으로 켠 장치만)
type BlkPlan = Option<(&'static dyn UsbSoundHook, UsbSoundPlan)>;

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
    /// USB 오디오 블록이 준 계획으로 켠 장치면 (블록 묶음, 계획) — 시작·멈춤·음 끄기를 블록에게 먼저 묻는다 (실패하면 같은 계획으로 내장 순서)
    blk: BlkPlan,
    /// 블록 시작 순서가 실패해 내장 순서로 돌아간 횟수
    pub blk_start_fail: u32,
    /// 끝점을 되살린 횟수
    pub recoveries: u32,
    /// 장치가 알려 준 제품 이름 (ASCII, 없으면 길이 0 — 셸 출력 장치 목록에 보임)
    name: [u8; NAME_MAX],
    name_len: u8,
    /// 시작할 때 음 끄기를 풀고 소리 크기를 0 dB 로 넣을 기능 단위 (전체 서술자에서 — 블록 길도 같이)
    level: uac::Level,
}

/// 제품 이름 최대 길이 (바이트)
pub const NAME_MAX: usize = 32;

impl Xhci {
    /// USB 오디오(재생)를 열거 때 붙일지. 기본은 끔 — 셸이 USB 오디오를 쓰기 전까지 열거 결과(지원 안 함 수 등)가 바뀌지 않게.
    pub fn enable_audio(&mut self, on: bool) {
        self.audio_ok = on;
    }

    /// 열거 중 오디오 장치를 붙일 차례인가(`probe` 가 묻는다).
    pub(super) fn wants_audio(&self, cfg: &[u8]) -> bool {
        self.audio_ok && uac::parse(cfg).is_some()
    }

    /// 장치를 설정하고 협상한다 (처음 열거와 뒤에 꽂힌 것이 같이 쓴다). USB 오디오 블록 묶음이 걸려 있으면 블록에게 먼저 묻고
    /// (`Done` + 계획 검사 통과 = 블록 계획), 아니면(`NotMine`·`Failed`·검사 거부·갈고리 없음) **같은 자리에서** 내장 해석으로 간다.
    /// 부르는 쪽이 이미 "재생 장치가 맞고 저속이 아님"을 확인했다(`func0`). 펌웨어를 부르지 않는다 (블록 둘레의 표시·감시 타이머는 갈고리 쪽이 부팅 때만).
    pub(super) fn negotiate_audio(&mut self, d: &mut Dev, cfg_bytes: &[u8], func0: AudioFn) -> Result<(AudioFn, Plan, BlkPlan), Error> {
        d.control_out(self, desc::set_configuration(func0.config_value))?;
        if let Some(h) = audioblk::hook() {
            let speed = match d.speed {
                Speed::Full => 1,
                Speed::Low => 2,
                Speed::High => 3,
                _ => 4,
            };
            let info = UsbDevInfo { vid: d.device.vendor, pid: d.device.product, bcd_usb: d.device.usb_version, speed, ..UsbDevInfo::default() };
            let mut out = UsbSoundPlan::default();
            let r = h.plan(&info, cfg_bytes, &mut CtlBridge(&mut Ep0 { d: &mut *d, x: &mut *self }), &mut out);
            match r {
                BlockResult::Done => match audioblk::plan_to_fn(&out) {
                    Ok((f, p)) => {
                        dnote!("uac blk plan ok {:04X}:{:04X} alt {}/{} rate={} ep={:02X}", d.device.vendor, d.device.product, out.iface, out.alt, out.rate, out.ep);
                        return Ok((f, p, Some((h, out))));
                    }
                    Err(why) => {
                        h.refused();
                        dnote!("uac blk plan refused ({why}) -> built-in");
                    }
                },
                BlockResult::Failed => dnote!("uac blk plan failed -> built-in"),
                BlockResult::NotMine => {}
            }
        }
        let plan = uac::plan(&func0, &mut Ep0 { d: &mut *d, x: &mut *self }).ok_or(Error::Unsupported("USB audio: no usable alternate setting"))?;
        Ok((func0, plan, None))
    }

    /// 서술자·협상·끝점 모양 계산까지(메모리를 잡지 않음) — 처음 열거(`setup_audio`)와 뒤에 꽂힌 것(`adopt_audio`)이 같이 쓴다.
    fn negotiate_all(&mut self, d: &mut Dev) -> Result<Negotiated, Error> {
        let cfg_bytes = d.cfg;
        let cfg_bytes = &cfg_bytes[..d.cfg_len];
        let Some(func0) = uac::find_audio(cfg_bytes) else {
            let skipped = uac::parse(cfg_bytes).map_or(0, |f| f.skipped);
            dnote!("uac unsupported {:04X}:{:04X}: no playback PCM Type I stream (skipped alts={skipped})", d.device.vendor, d.device.product);
            return Err(Error::Unsupported("USB audio without playback PCM stream"));
        };
        if d.speed == Speed::Low {
            dnote!("uac unsupported: low-speed device");
            return Err(Error::Unsupported("low-speed USB audio"));
        }
        let (func, plan, blk) = self.negotiate_audio(d, cfg_bytes, func0)?;
        // 소리 크기·음 끄기 단위는 전체 서술자에서 (블록 계획은 클록만 옮기므로) — 고른 대체 설정의 스트리밍 단자로 찾는다
        let chosen = func.alt(&plan.choice);
        let level = uac::Level::find(&func0, func0.terminal_of(chosen.iface, chosen.alt).unwrap_or(func0.alts[0].terminal));
        // 제품 이름 (iProduct, 영어 0x0409) — 출력 장치 목록에 보일 글. 못 읽어도(거절·없음) 그대로 진행
        let mut name = [0u8; NAME_MAX];
        let mut name_len = 0;
        if d.device.i_product != 0 {
            let mut sb = [0u8; 2 + 2 * NAME_MAX];
            if d.control_in(self, usb_host::cdc_ecm::get_string(d.device.i_product, 0x0409, sb.len() as u16), &mut sb).is_ok() {
                name_len = desc::string_ascii(&sb, &mut name) as u8;
            }
        }
        dnote!("uac name \"{}\"", core::str::from_utf8(&name[..usize::from(name_len)]).unwrap_or("?"));
        let a = *func.alt(&plan.choice);
        let pcm = func.pcm(&plan.choice);
        let high_speed = !matches!(d.speed, Speed::Full | Speed::Low);
        let cfg = IsoCfg::new(a.max_packet, a.burst, a.mult, ctx::isoch_interval(d.speed, a.interval), DEPTH_US, IOC_US);
        let max_depth = IsoCfg::new(a.max_packet, a.burst, a.mult, ctx::isoch_interval(d.speed, a.interval), MAX_DEPTH_US, IOC_US).depth;
        let mut fb_info = None;
        if let Some(fb) = a.fb {
            let ival = ctx::isoch_interval(d.speed, fb.interval);
            let e = isoch::esit_us(ival);
            let c = IsoCfg::new(fb.max_packet, 0, 0, ival, 8 * e, 4 * e);
            fb_info = Some(FbInfo { cfg: c, slot: usize::from(fb.max_packet).max(4), count: c.depth + 1, dci: ctx::dci(fb.addr) });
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
        dnote!("uac level fu mute={:?} vol={:?}", level.mute, level.vol);
        Ok(Negotiated { func, plan, blk, pcm, cfg, max_depth, high_speed, dci: ctx::dci(a.ep), fb: fb_info, name, name_len, level })
    }

    /// USB 오디오: 설정 → 협상(UAC2 는 클록 RANGE) → 링·패킷 버퍼 잡기. 끝점은 [`UsbAudio::start`] 에서 켠다.
    pub(super) fn setup_audio(&mut self, t: &BspToken, mut d: Dev) -> Result<UsbAudio, Error> {
        let n = self.negotiate_all(&mut d)?;
        let pci = self.pci;
        let out_buf = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
        // 칸 크기·수는 뒤에 꽂힌 장치 때문에 나중에 같은 버퍼를 다시 쓸 수 있게 `spare_audio` 와 같은 고정 최소값(피드백 버퍼도 늘 하나 둔다)
        let bufs = DmaPackets::alloc(self, t, n.cfg.max_payload().max(SPARE_SLOT), isoch::MAX_TDS + 1)?;
        let fb_bufs = DmaPackets::alloc(self, t, n.fb.map_or(0, |f| f.slot).max(SPARE_FB_SLOT), SPARE_FB_COUNT)?;
        let fb_mem = DmaTrbs(pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?);
        Ok(UsbAudio::assemble(d, n, DmaTrbs(out_buf), bufs, Some(fb_mem), Some(fb_bufs)))
    }

    /// 뒤에 꽂힌 USB 오디오용 빈 버퍼 한 벌 (장치 버퍼·출력 링·패킷 버퍼·피드백 링·버퍼). 메인 코어(넘겨받기 전)에서만 부른다.
    /// 크기는 흔한 장치(스테레오 ≤ 192 kHz·32비트)에 맞춘 고정값 — 더 큰 것이 꽂히면 붙이지 못한다(`adopt_audio`).
    pub fn spare_audio(&mut self, t: &BspToken) -> Option<AudioSpare> {
        let d = self.spare_dev(t)?;
        let pci = self.pci;
        let out_mem = DmaTrbs(pci.dma_alloc(t, RING_PAGES)?);
        let bufs = DmaPackets::alloc(self, t, SPARE_SLOT, isoch::MAX_TDS + 1).ok()?;
        let fb_mem = DmaTrbs(pci.dma_alloc(t, RING_PAGES)?);
        let fb_bufs = DmaPackets::alloc(self, t, SPARE_FB_SLOT, SPARE_FB_COUNT).ok()?;
        Some(AudioSpare { d, out_mem, bufs, fb_mem, fb_bufs })
    }

    /// 주소까지 준 장치 `from` 을 USB 오디오로 붙인다(처음 열거와 같은 협상). 빈 버퍼 `slot.spare` 를 쓰고 새 메모리를 잡지 않으며 펌웨어를 부르지 않는다(IO 코어).
    /// 붙이면 `slot.dev` 에 장치가 서고 `from` 에는 빈 장치 버퍼가 남는다. 못 붙이면 `from`·`slot.spare` 는 그대로(부른 쪽이 슬롯을 돌려준다).
    pub(super) fn adopt_audio(&mut self, from: &mut Dev, slot: &mut AudioSlot) -> Result<(), Error> {
        if slot.dev.is_some() || slot.spare.is_none() {
            return Err(Error::NoDevice);
        }
        let n = self.negotiate_all(from)?;
        let sp_ref = slot.spare.as_ref().ok_or(Error::NoDevice)?;
        let fb_fits = n.fb.is_none_or(|f| f.slot <= sp_ref.fb_bufs.slot && f.count <= sp_ref.fb_bufs.count);
        if n.cfg.max_payload() > sp_ref.bufs.slot || n.max_depth + 1 > sp_ref.bufs.count || !fb_fits {
            dnote!("uac too big for the spare buffers: payload={} fb={:?}", n.cfg.max_payload(), n.fb.map(|f| f.slot));
            return Err(Error::Unsupported("USB audio larger than the spare buffers"));
        }
        let Some(AudioSpare { d, out_mem, bufs, fb_mem, fb_bufs }) = slot.spare.take() else { return Err(Error::NoDevice) };
        let dev = core::mem::replace(from, d);
        // 피드백 끝점이 없는 장치도 빈 피드백 버퍼를 들고 있어야 빠졌을 때 되돌릴 수 있다 (`start` 는 `fb_dci`·`fb_cfg` 가 있을 때만 쓴다)
        slot.dev = Some(UsbAudio::assemble(dev, n, out_mem, bufs, Some(fb_mem), Some(fb_bufs)));
        Ok(())
    }

}

/// 서술자·협상으로 정한 것 (메모리를 잡기 전)
struct Negotiated {
    func: AudioFn,
    plan: Plan,
    blk: BlkPlan,
    pcm: Pcm,
    cfg: IsoCfg,
    max_depth: usize,
    high_speed: bool,
    dci: usize,
    fb: Option<FbInfo>,
    name: [u8; NAME_MAX],
    name_len: u8,
    level: uac::Level,
}

/// 피드백 끝점 모양
#[derive(Clone, Copy)]
struct FbInfo {
    cfg: IsoCfg,
    slot: usize,
    count: usize,
    dci: usize,
}

/// 뒤에 꽂힌 USB 오디오를 위해 미리 잡아 둔 패킷 한 칸 크기(바이트). 스테레오 192 kHz·32비트의 1 ms(1536)는 못 넣는다 — 흔한 것(≤ 96 kHz·32비트·스테레오 = 768/ms)까지.
const SPARE_SLOT: usize = 1024;
/// 피드백 패킷 칸 크기·수
const SPARE_FB_SLOT: usize = 16;
const SPARE_FB_COUNT: usize = 16;

/// 장치가 없는 USB 오디오 버퍼 한 벌 ([`Xhci::spare_audio`]).
pub struct AudioSpare {
    d: Dev,
    out_mem: DmaTrbs,
    bufs: DmaPackets,
    fb_mem: DmaTrbs,
    fb_bufs: DmaPackets,
}

/// USB 오디오 자리: 붙어 있는 장치(있으면)와 빈 버퍼(장치가 없을 때). 둘 중 하나만 `Some` (잡지 못했으면 둘 다 `None`).
#[derive(Default)]
pub struct AudioSlot {
    pub spare: Option<AudioSpare>,
    pub dev: Option<UsbAudio>,
}

impl AudioSlot {
    pub fn free(self, t: &BspToken) {
        if let Some(a) = self.dev {
            a.free(t);
        }
        if let Some(s) = self.spare {
            s.d.free(t);
            s.out_mem.0.free(t);
            s.bufs.free(t);
            s.fb_mem.0.free(t);
            s.fb_bufs.free(t);
        }
    }
}

impl UsbAudio {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    /// 장치가 알려 준 제품 이름 (ASCII, 없으면 빈 것)
    pub fn name(&self) -> &[u8] {
        &self.name[..usize::from(self.name_len).min(NAME_MAX)]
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

    /// TD 버퍼에 넣은 소리의 가장 큰 크기 (지난번 부른 뒤) — 시험판 10 초 줄
    pub fn take_td_peak(&mut self) -> u16 {
        self.out.as_mut().map_or(0, OutStream::take_peak)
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

    /// 블록 계획으로 켠 장치인가 (PC 기억 "됨/안 됨" 근거)
    pub fn via_block(&self) -> bool {
        self.blk.is_some()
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
        let blk_rate = match self.blk {
            Some((h, p)) => {
                let r = h.start(&p, &mut CtlBridge(&mut Ep0 { d: &mut self.d, x: &mut *x }));
                if r.is_none() {
                    self.blk_start_fail += 1;
                    dnote!("uac blk start failed -> built-in start");
                }
                r
            }
            None => None,
        };
        let started = match blk_rate {
            Some(r) => Ok(r),
            None => uac::start(&self.func, &self.plan, &mut Ep0 { d: &mut self.d, x: &mut *x }),
        };
        let rate = match started {
            Ok(r) => r,
            Err(c) => {
                self.out_mem = Some(out_mem);
                return Err(Error::Transfer(c));
            }
        };
        // 음 끄기 풀기·소리 크기 0 dB (블록 길이든 내장 길이든 여기서 — 블록은 바꾸지 않음). 값싼 UAC1 장치는 켜질 때 가장 작은 소리·음 끔이라
        // 이것 없이는 TD 가 돌아도 소리가 안 난다 (2026-12-19 AB13X 0020:0B21). 실패해도 재생은 계속.
        let lv = uac::apply_level(&self.level, &mut Ep0 { d: &mut self.d, x: &mut *x });
        if let Some(u) = lv.mute_unit {
            dnote!("uac mute off fu={u} ok={}", lv.unmute_ok);
        }
        for v in lv.vol.iter().flatten() {
            dnote!("uac vol fu={} ch={} min={} max={} res={} set={} range={} ok={}", v.unit, v.ch, v.min, v.max, v.res, v.set, v.range_ok, v.ok);
        }
        if self.level.vol.is_none() {
            dnote!("uac vol none (no volume control on the playback path)");
        }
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
        let blk_mute = self.blk.and_then(|(h, p)| h.mute(&p, on, &mut CtlBridge(&mut Ep0 { d: &mut self.d, x: &mut *x })));
        self.hw_mute = match blk_mute {
            Some(b) => b,
            None => uac::mute(&self.func, &self.plan, on, &mut Ep0 { d: &mut self.d, x: &mut *x }),
        };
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
        let blk_stop = self.blk.is_some_and(|(h, p)| h.stop(&p, &mut CtlBridge(&mut Ep0 { d: &mut self.d, x: &mut *x })));
        let s = if blk_stop { Ok(()) } else { uac::stop(&self.func, &self.plan, &mut Ep0 { d: &mut self.d, x: &mut *x }) };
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

impl UsbAudio {
    /// 협상 결과와 버퍼로 장치 손잡이를 만든다.
    fn assemble(d: Dev, n: Negotiated, out_mem: DmaTrbs, bufs: DmaPackets, fb_mem: Option<DmaTrbs>, fb_bufs: Option<DmaPackets>) -> Self {
        Self {
            dci: n.dci,
            fb_dci: n.fb.map(|f| f.dci),
            cfg: n.cfg,
            fb_cfg: n.fb.map(|f| f.cfg),
            out_mem: Some(out_mem),
            out: None,
            bufs,
            fb_mem,
            fb: None,
            fb_bufs,
            pcm: n.pcm,
            ring_frames: 0,
            running: false,
            muted: false,
            hw_mute: false,
            high_speed: n.high_speed,
            blk: n.blk,
            blk_start_fail: 0,
            recoveries: 0,
            d,
            func: n.func,
            plan: n.plan,
            name: n.name,
            name_len: n.name_len,
            level: n.level,
        }
    }

    /// 장치 버퍼(`Dev`) — 빠짐 살피기가 꽂힌 자리를 알아낼 때
    pub(super) fn dev(&self) -> &Dev {
        &self.d
    }

    /// 빠진 장치의 버퍼를 빈 한 벌로 되돌린다 (슬롯은 부른 쪽이 이미 돌려줌). 진행 중이던 스트림의 링도 거둔다.
    pub(super) fn into_spare(self) -> Option<AudioSpare> {
        let Self { mut d, out_mem, out, bufs, fb_mem, fb, fb_bufs, .. } = self;
        d.slot = 0;
        let out_mem = out.map(OutStream::into_mem).or(out_mem);
        let fb_mem = fb.map(InStream::into_mem).or(fb_mem);
        Some(AudioSpare { d, out_mem: out_mem?, bufs, fb_mem: fb_mem?, fb_bufs: fb_bufs? })
    }
}

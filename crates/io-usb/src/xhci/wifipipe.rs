// made in Kim.T.W. 수정일 : 2026-12-30
//! USB 무선 동글(MT7610U …)의 USB 길: 제조사 제어 요청(EP0) + 벌크 링 4개 — 보내기 0 = MCU 명령·펌웨어, 1 = BE(데이터),
//! 받기 0 = 받은 프레임, 1 = MCU 응답. drvabi [`UsbWifiIo`] 를 구현해 drvmgr 가 USB 무선 블록에 잇는다 (IO 코어에서만).
//!
//! 오래 막지 않는다 (마스터님 규칙: MSX·소리는 USB 를 기다리지 않는다):
//! - 제어·벌크 OUT 하나는 부른 쪽 한도(최대 100 ms, drvabi `CTL_TIMEOUT_MS`·`BULK_TIMEOUT_MS`)까지만 기다린다 — 보통 5 s 인 전송 한도를
//!   이 부름 동안만 줄인다. 기다리는 동안에도 컨트롤러는 다른 장치(USB 소리 등)를 돌본다 (`Xhci::transfer` 의 `run_idle`).
//! - 벌크 IN 은 걸어 둔 요청이 끝났는지만 보고 바로 돌아온다 (없으면 0).

use super::*;
use drvabi::usbwifi::{BULK_TIMEOUT_MS, CTL_TIMEOUT_MS, MAX_BULK_LEN, MAX_DELAY_US, USB_DEV_BASE, USB_FORBIDDEN, USB_NO_DEVICE, UsbWifiIo};

/// 받은 프레임 요청 길이 (MT76x0U 한 번의 받기 묶음, 리눅스 `MT_RX_URB_SIZE` 보다 작게 — 한 쪽 4 장)
pub const RX_LEN: usize = 16 * 1024;
/// MCU 응답 요청 길이 (리눅스 `MCU_RESP_URB_SIZE`)
pub const RESP_LEN: usize = 1024;

/// 동글 하나의 USB 길
pub struct UsbWifiPipe {
    d: Dev,
    /// 0 = 명령 끝점, 1 = BE 끝점
    out: [OutRing; 2],
    /// 보내기 버퍼 안의 시작 자리 (64 KiB 경계를 넘지 않게)
    out_off: [usize; 2],
    /// 0 = 받은 프레임, 1 = MCU 응답
    inr: [InRing; 2],
    pub seen: UsbWifiSeen,
    pub roles: usbwifi::Mt76Eps,
    /// 장치가 사라짐 (호스트 오류·끝점 포기)
    gone: bool,
}

/// 보내기 링 둘·자리 둘·받기 링 둘
type Rings = ([OutRing; 2], [usize; 2], [InRing; 2]);

/// 16 KiB 가 64 KiB 경계를 넘지 않는 자리 (두 배를 잡은 버퍼 안)
fn no_cross(dev: u64, len: usize) -> usize {
    if (dev & 0xFFFF) as usize + len > 0x1_0000 { 0x1_0000 - (dev & 0xFFFF) as usize } else { 0 }
}

impl Xhci {
    /// 알아본 동글에 벌크 끝점 4개를 켜고 링·버퍼를 잡는다 (설정은 [`Xhci::peek_usb_wifi`] 가 이미 골랐다). 못 하면 장치를 돌려준다
    #[allow(clippy::result_large_err)] // 못 쓰는 장치는 버퍼째 돌려줘야 한다(부팅 때 한 번)
    pub(super) fn setup_usb_wifi(&mut self, t: &BspToken, mut d: Dev, seen: UsbWifiSeen) -> Result<UsbWifiPipe, (Error, Dev)> {
        let Some(roles) = usbwifi::mt76_roles(&seen.eps) else { return Err((Error::Unsupported("usb wifi endpoints"), d)) };
        if !seen.configured {
            return Err((Error::Unsupported("usb wifi not configured"), d));
        }
        // 속도에 안 맞는 최대 패킷(전속으로 올라온 동글 + 서술자 512)은 컨트롤러가 Parameter Error(17)로 거절한다 — 보내 보지 않고 이유를 적는다
        if !usbwifi::bulk_mps_valid(d.speed, seen.eps.in_max_packet) || !usbwifi::bulk_mps_valid(d.speed, seen.eps.out_max_packet) {
            dnote!("usbwifi p{} speed={:?} but bulk mps={}/{}: not valid, rings skipped (replug/power-cycle the dongle)", d.port, d.speed, seen.eps.in_max_packet, seen.eps.out_max_packet);
            return Err((Error::Unsupported("usb wifi speed"), d));
        }
        match self.wifi_rings(t, &mut d, &seen, &roles) {
            Ok((out, out_off, inr)) => Ok(UsbWifiPipe { d, out, out_off, inr, seen, roles, gone: false }),
            Err(e) => Err((e, d)),
        }
    }

    fn wifi_rings(&mut self, t: &BspToken, d: &mut Dev, seen: &UsbWifiSeen, r: &usbwifi::Mt76Eps) -> Result<Rings, Error> {
        let pci = self.pci;
        let c64 = self.ctx64;
        let pages = MAX_BULK_LEN.div_ceil(4096) * 2;
        let mk_out = |ep: u8| -> Result<(OutRing, usize), Error> {
            let ring = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
            let buf = pci.dma_alloc(t, pages).ok_or(Error::Alloc)?;
            let off = no_cross(buf.dev, MAX_BULK_LEN);
            let dev = ring.dev;
            Ok((OutRing { ring: ProducerRing::new(DmaTrbs(ring), dev).map_err(|_| Error::Ring)?, buf, dci: ctx::dci(ep) }, off))
        };
        let (o0, off0) = mk_out(r.cmd)?;
        let (o1, off1) = mk_out(r.ac[0])?;
        let mk_in = |ep: u8, len: usize| -> Result<InRing, Error> {
            let ring = pci.dma_alloc(t, RING_PAGES).ok_or(Error::Alloc)?;
            let n = len.div_ceil(4096);
            let rep = pci.dma_alloc(t, if n > 1 { n * 2 } else { 1 }).ok_or(Error::Alloc)?;
            let off = if n > 1 { no_cross(rep.dev, len) } else { 0 };
            let dev = ring.dev;
            let mut i = InRing::new(ProducerRing::new(DmaTrbs(ring), dev).map_err(|_| Error::Ring)?, rep, ctx::dci(ep), ep, len, d.tt.is_none());
            i.off = off;
            Ok(i)
        };
        let i0 = mk_in(r.rx, RX_LEN)?;
        let i1 = mk_in(r.cmd_resp, RESP_LEN)?;
        let dcis = [o0.dci, o1.dci, i0.dci, i1.dci];
        let flags = dcis.iter().fold(1u32, |f, &x| f | (1 << x));
        let max_dci = dcis.iter().copied().max().unwrap_or(1);
        d.in_ctx.zero();
        put_ctx(&d.in_ctx, 0, ctx::input_control(flags, 0), c64);
        put_ctx(&d.in_ctx, 1, ctx::slot_ext(d.speed, d.port, max_dci as u8, d.route, d.tt, None), c64);
        put_ctx(&d.in_ctx, 1 + o0.dci, ctx::endpoint(EpType::BulkOut, seen.eps.out_max_packet, 0, 0, o0.ring.start().0, 1024), c64);
        put_ctx(&d.in_ctx, 1 + o1.dci, ctx::endpoint(EpType::BulkOut, seen.eps.out_max_packet, 0, 0, o1.ring.start().0, 1024), c64);
        put_ctx(&d.in_ctx, 1 + i0.dci, ctx::endpoint(EpType::BulkIn, seen.eps.in_max_packet, 0, 0, i0.ring.start().0, 1024), c64);
        put_ctx(&d.in_ctx, 1 + i1.dci, ctx::endpoint(EpType::BulkIn, seen.eps.in_max_packet, 0, 0, i1.ring.start().0, 1024), c64);
        dnote!("usbwifi.cfg slot={} spd={:?} add={flags:X} ents={max_dci} dci={:?} mps={}/{}", d.slot, d.speed, dcis, seen.eps.in_max_packet, seen.eps.out_max_packet);
        self.command(Trb::configure_endpoint(d.in_ctx.dev, d.slot))?;
        Ok(([o0, o1], [off0, off1], [i0, i1]))
    }
}

/// 기록용 xHCI 완료 코드 (255 = 시간 초과, 6 = 막힘, 4 = 전송 오류, -3 = 그 밖)
fn cc_of(e: &Error) -> i32 {
    match e {
        Error::Transfer(c) => i32::from(*c),
        Error::Timeout(_) => 255,
        _ => -3,
    }
}

fn map_err(e: Error) -> i32 {
    match e {
        Error::Transfer(c) => USB_DEV_BASE - i32::from(c),
        Error::Timeout(_) => USB_DEV_BASE - 0xFF,
        _ => USB_NO_DEVICE,
    }
}

impl UsbWifiPipe {
    pub fn vendor_product(&self) -> (u16, u16) {
        (self.d.device.vendor, self.d.device.product)
    }

    pub fn port(&self) -> u8 {
        self.d.port
    }

    /// 켜기에 실패한 뒤 **한 번**: 동글이 아직 살아 있나 보는 표준 요청 몇 개 (블록은 표준 요청을 못 보내므로 호스트가 한다).
    /// 장치 상태·설정 번호·장치 서술자(번호가 그대로인가 = 다시 열거되지 않았나)·제조사 읽기(MAC_CSR0)·컨트롤러 상태를 줄 몇 개로 적는다.
    /// 줄 하나는 로그에서 110 바이트에서 잘리므로 짧게. 요청마다 50 ms 한도 — 실패 뒤 한 번뿐이라 부팅 중 메인 코어에서 불러도 된다.
    pub fn diag(&mut self, x: &mut Xhci, mut out: impl FnMut(core::fmt::Arguments<'_>)) {
        if self.gone {
            out(format_args!("usbwifi.diag host already marked the device gone (xhci dead={})", x.dead));
            return;
        }
        let old = x.xfer_limit_us;
        x.xfer_limit_us = 50_000;
        let mut b2 = [0u8; 2];
        let r = self.d.control_in(x, [0x80, 0x00, 0, 0, 0, 0, 2, 0], &mut b2);
        match r {
            Ok(()) => out(format_args!("usbwifi.diag GET_STATUS ok {:04X} (bit0 self-powered, bit1 remote wakeup)", u16::from_le_bytes(b2))),
            Err(e) => out(format_args!("usbwifi.diag GET_STATUS fail cc={}", cc_of(&e))),
        }
        let mut b1 = [0u8; 1];
        match self.d.control_in(x, [0x80, 0x08, 0, 0, 0, 0, 1, 0], &mut b1) {
            Ok(()) => out(format_args!("usbwifi.diag GET_CONFIGURATION ok {} (want {})", b1[0], self.seen.eps.config_value)),
            Err(e) => out(format_args!("usbwifi.diag GET_CONFIGURATION fail cc={}", cc_of(&e))),
        }
        let mut dd = [0u8; 18];
        match self.d.control_in(x, [0x80, 0x06, 0, 1, 0, 0, 18, 0], &mut dd) {
            Ok(()) => {
                let (v, p) = (u16::from_le_bytes([dd[8], dd[9]]), u16::from_le_bytes([dd[10], dd[11]]));
                let (v0, p0) = self.vendor_product();
                out(format_args!("usbwifi.diag device desc {v:04X}:{p:04X} mps0={} (was {v0:04X}:{p0:04X}; same={})", dd[7], v == v0 && p == p0));
            }
            Err(e) => out(format_args!("usbwifi.diag GET_DESCRIPTOR fail cc={}", cc_of(&e))),
        }
        let mut c0 = [0u8; 4];
        match self.d.control_in(x, [0xC0, 0x07, 0, 0, 0x00, 0x10, 4, 0], &mut c0) {
            Ok(()) => out(format_args!("usbwifi.diag vendor read MAC_CSR0 ok {:08X}", u32::from_le_bytes(c0))),
            Err(e) => out(format_args!("usbwifi.diag vendor read MAC_CSR0 fail cc={}", cc_of(&e))),
        }
        out(format_args!("usbwifi.diag xhci usbsts={:08X} dead={} slot={} port={}", x.op.read32(USBSTS), x.dead, self.d.slot, self.d.port));
        x.xfer_limit_us = old;
    }

    pub fn is_gone(&self) -> bool {
        self.gone
    }

    /// 이 걸음 동안만 쓰는 USB 길 ([`UsbWifiIo`])
    pub fn io<'a>(&'a mut self, x: &'a mut Xhci) -> PipeIo<'a> {
        PipeIo { x, p: self }
    }

    pub fn free(self, t: &BspToken) {
        let Self { d, out, inr, .. } = self;
        d.free(t);
        for i in inr {
            i.free(t);
        }
        for o in out {
            o.ring.into_mem().0.free(t);
            o.buf.free(t);
        }
    }
}

/// [`UsbWifiPipe`] + 컨트롤러 — 한 걸음 동안만 빌린다
pub struct PipeIo<'a> {
    x: &'a mut Xhci,
    p: &'a mut UsbWifiPipe,
}

impl PipeIo<'_> {
    /// 전송 한도를 잠깐 줄이고 `f` 를 부른다
    fn limited<R>(&mut self, ms: u32, f: impl FnOnce(&mut Xhci, &mut UsbWifiPipe) -> R) -> R {
        let old = self.x.xfer_limit_us;
        self.x.xfer_limit_us = u64::from(ms.clamp(1, 100)) * 1000;
        let r = f(self.x, self.p);
        self.x.xfer_limit_us = old;
        if self.x.dead {
            self.p.gone = true;
        }
        r
    }
}

impl UsbWifiIo for PipeIo<'_> {
    fn ctl(&mut self, req_type: u8, req: u8, value: u16, index: u16, buf: &mut [u8], timeout_ms: u32) -> i32 {
        if self.p.gone {
            return USB_NO_DEVICE;
        }
        if (req_type != 0x40 && req_type != 0xC0) || buf.len() > 1024 {
            return USB_FORBIDDEN;
        }
        let (v, i, l) = (value.to_le_bytes(), index.to_le_bytes(), (buf.len() as u16).to_le_bytes());
        let setup = [req_type, req, v[0], v[1], i[0], i[1], l[0], l[1]];
        self.limited(timeout_ms.min(CTL_TIMEOUT_MS), |x, p| {
            let r = if req_type & 0x80 != 0 {
                p.d.control_in(x, setup, buf)
            } else if buf.is_empty() {
                p.d.control_out(x, setup)
            } else {
                p.d.control_out_data(x, setup, buf)
            };
            match r {
                Ok(()) => buf.len() as i32,
                Err(e) => map_err(e),
            }
        })
    }

    fn bulk_out(&mut self, ep: u32, data: &[u8], timeout_ms: u32) -> i32 {
        if self.p.gone {
            return USB_NO_DEVICE;
        }
        let k = match ep {
            0 => 0usize,
            1 => 1,
            _ => return USB_FORBIDDEN,
        };
        if data.is_empty() || data.len() > MAX_BULK_LEN {
            return USB_FORBIDDEN;
        }
        self.limited(timeout_ms.min(BULK_TIMEOUT_MS), |x, p| {
            let (o, off) = (&mut p.out[k], p.out_off[k]);
            o.buf.write_bytes(off, data);
            let trbs = [Trb::normal(o.buf.dev + off as u64, data.len() as u32, ctl::IOC)];
            match x.transfer(p.d.slot, p.d.port, o.dci, &mut o.ring, &p.d.out_ctx, &trbs) {
                Ok((c, _)) if c == code::SUCCESS => 0,
                Ok((c, _)) => USB_DEV_BASE - i32::from(c),
                Err(e) => map_err(e),
            }
        })
    }

    fn bulk_in(&mut self, ep: u32, buf: &mut [u8]) -> i64 {
        if self.p.gone {
            return i64::from(USB_NO_DEVICE);
        }
        let k = match ep {
            0 => 0usize,
            1 => 1,
            _ => return i64::from(USB_FORBIDDEN),
        };
        let slot = self.p.d.slot;
        let UsbWifiPipe { d, inr, .. } = &mut *self.p;
        let r = &mut inr[k];
        let got = r.poll_len(self.x, slot, Some(&d.out_ctx), buf);
        r.clear_if_needed(self.x, 0, Some(d));
        if r.gave_up {
            self.p.gone = true;
            return i64::from(USB_NO_DEVICE);
        }
        got.map_or(0, |n| n as i64)
    }

    fn ms(&mut self) -> u32 {
        (hal::time::tsc() / (self.x.clk.ticks_per_us.max(1) * 1000)) as u32
    }

    fn delay_us(&mut self, us: u32) {
        self.x.clk.wait(u64::from(us.min(MAX_DELAY_US)), || false);
    }
}


// made in Kim.T.W. 수정일 : 2026-12-19
//! USB 무선 블록(WIFI 종류의 USB 변형, `drvabi::usbwifi`)의 관리자 쪽: 표 확인·올리기·호스트 다리(예산)·`WifiDev` 바꾸개.
//!
//! - [`check_usb_wifi_table`]·[`load_usb_wifi`]: 공통 PE 적재기로 펼치고 **USB 무선 표**([`UsbWifiApi`])를 확인한다.
//!   PCIe 무선 적재기([`crate::load::load`])는 이 표를 "size" 로 거절한다 (옛 X86MSX 도 같음 — 같은 부팅에서 다른 후보로).
//! - [`UsbWifiBlock`]: 올린 블록 하나. 호스트 표([`UsbWifiHost`])를 만들어 주고, 부를 때마다 **예산**(제어 64·벌크 16·벽시계 60 ms)을 매기며
//!   **허락한 요청만**(제조사 요청 0x40·0xC0, 64 바이트 이하 / 끝점 번호 안 / 벌크 16 KB 이하) 장치에 보낸다.
//! - [`UsbWifiDev`]: `wifi::dev::WifiDev` 로 바꾼 것. USB 를 만지는 함수는 **IO 코어가 이 걸음 동안만 걸어 준 손잡이**([`UsbWifiDev::with_io`])가 있을 때만
//!   부른다 — 손잡이가 없으면 블록을 부르지 않고 "못 함" 을 돌려준다. 블록 안에서 패닉이 나면(`fatal`) 그 뒤로는 안 부른다.

use core::cell::Cell;

use drvabi::usbwifi::{
    BULK_TIMEOUT_MS, CTL_TIMEOUT_MS, MAX_BULK, MAX_BULK_LEN, MAX_CTL, MAX_CTL_LEN, MAX_DELAY_US, MAX_WALL_MS, USB_BUDGET, USB_DEV_BASE, USB_FORBIDDEN, USB_NO_DEVICE, USB_WIFI_FN_OFF, USB_WIFI_FNS, UsbWifiApi, UsbWifiHost,
    UsbWifiIo, VARIANT_USB_WIFI,
};
use drvabi::{ABI_MAX, ABI_V1, AS_DONE, AS_FAILED, AS_WORKING, ApC, CLASS_WIFI, Ctx, DRV_MAGIC, DrvFiles, ENTRY_MAGIC, EntryFn, HOST_MAGIC, KeyC, PciId, unpack};
use wifi::dev::{AssocState, DevState, KeyInfo, LinkState, WifiDev};
use wifi::dot11::{Ap, ApList};

use crate::load::{HEADER, LoadErr};
use crate::pe;
use crate::wifi::{ap_from_c, ap_to_c, dev_state};

/// 논리 보내기 끝점 최대 번호 (0 = 명령, 1..4 = AC, 5 = HCCA)
pub const MAX_OUT_EP: u32 = 5;
/// 논리 받기 끝점 최대 번호 (0 = 받은 프레임, 1 = MCU 응답)
pub const MAX_IN_EP: u32 = 1;

fn rd32(m: &[u8], o: usize) -> Option<u32> {
    Some(u32::from_le_bytes(m.get(o..o + 4)?.try_into().ok()?))
}
fn rd64(m: &[u8], o: usize) -> Option<u64> {
    Some(u64::from_le_bytes(m.get(o..o + 8)?.try_into().ok()?))
}

/// 올린 USB 무선 블록 (적재 결과)
#[derive(Clone, Copy)]
pub struct LoadedUsbWifi {
    pub api: &'static UsbWifiApi,
    pub base: usize,
    pub image_size: usize,
    pub abi: u32,
    pub name: &'static str,
    /// USB `vid:pid`
    pub ids: &'static [PciId],
    pub relocs: usize,
}

/// 이미지 `m`(주소 `base`) 안의 USB 무선 표 자리 `off` 를 확인한다. 됐으면 표의 판.
/// 공통 머리(표지·판·크기·종류=WIFI·이름·장치 표) + 규칙(첫 칸 `variant` = USB 무선, 크기 = v1 크기, 함수 21 칸이 이미지 안, MMIO·DMA 요구 0).
pub fn check_usb_wifi_table(m: &[u8], base: u64, off: usize) -> Result<u32, LoadErr> {
    let in_img = |a: u64, len: u64| a >= base && a.checked_add(len).is_some_and(|e| e <= base + m.len() as u64);
    if !off.is_multiple_of(8) || off + HEADER > m.len() {
        return Err(LoadErr::Table("place"));
    }
    if rd32(m, off) != Some(DRV_MAGIC) {
        return Err(LoadErr::Table("magic"));
    }
    let abi = rd32(m, off + 4).unwrap_or(0);
    let size = rd32(m, off + 8).unwrap_or(0) as usize;
    let class = rd32(m, off + 12).unwrap_or(0);
    if abi < ABI_V1 {
        return Err(LoadErr::Table("abi"));
    }
    if size < HEADER || off + size > m.len() {
        return Err(LoadErr::Table("size"));
    }
    if class != CLASS_WIFI {
        return Err(LoadErr::Class { want: CLASS_WIFI, got: class });
    }
    if rd32(m, off + HEADER) != Some(VARIANT_USB_WIFI) {
        return Err(LoadErr::Table("variant"));
    }
    let (name, name_len) = (rd64(m, off + 24).unwrap_or(0), rd64(m, off + 32).unwrap_or(0));
    let (ids, ids_len) = (rd64(m, off + 40).unwrap_or(0), rd64(m, off + 48).unwrap_or(0));
    if name_len == 0 || name_len > 96 || !in_img(name, name_len) {
        return Err(LoadErr::Table("name"));
    }
    if ids_len == 0 || ids_len > 64 || ids % 2 != 0 || !in_img(ids, ids_len * 4) {
        return Err(LoadErr::Table("ids"));
    }
    let no = (name - base) as usize;
    if core::str::from_utf8(&m[no..no + name_len as usize]).is_err() {
        return Err(LoadErr::Table("name"));
    }
    let v1 = core::mem::size_of::<UsbWifiApi>();
    if (abi == ABI_V1 && size != v1) || size < v1 {
        return Err(LoadErr::Table("size"));
    }
    if rd32(m, off + 56) != Some(0) || rd64(m, off + 64) != Some(0) || rd64(m, off + 72) != Some(0) {
        return Err(LoadErr::Table("bar"));
    }
    for i in 0..USB_WIFI_FNS {
        let f = rd64(m, off + USB_WIFI_FN_OFF + 8 * i).unwrap_or(0);
        if !in_img(f, 1) {
            return Err(LoadErr::Table("fn"));
        }
    }
    Ok(abi)
}

/// .DRV 바이트 `img` 를 `mem` 에 펼쳐 진입점을 부르고 USB 무선 표를 확인한다.
///
/// # Safety
/// [`crate::load::load`] 와 같다 (`mem` 은 실행할 수 있는 메모리, 지문을 확인한 드라이버).
pub unsafe fn load_usb_wifi(img: &[u8], mem: &'static mut [u8]) -> Result<LoadedUsbWifi, LoadErr> {
    let info = pe::parse(img).map_err(LoadErr::Pe)?;
    let base = mem.as_ptr() as u64;
    let relocs = pe::map(img, mem, base).map_err(LoadErr::Pe)?;
    // SAFETY: 진입점은 방금 펼치고 재배치한 이미지 안의 `efi_main` (drvabi 모양). 부르는 쪽이 실행 가능한 메모리를 줬다.
    let entry: EntryFn = unsafe { core::mem::transmute::<usize, EntryFn>(base as usize + info.entry) };
    let t = entry(ENTRY_MAGIC, u64::from(ABI_MAX));
    if t == 0 {
        return Err(LoadErr::NoTable);
    }
    let off = (t as u64).checked_sub(base).filter(|&o| o < info.image_size as u64).ok_or(LoadErr::Table("place"))? as usize;
    // SAFETY: 이미지 메모리 (`mem` 과 같은 곳) — 드라이버가 정적 값을 바꿨을 수 있어 새로 본다.
    let now: &[u8] = unsafe { core::slice::from_raw_parts(base as usize as *const u8, info.image_size) };
    let abi = check_usb_wifi_table(now, base, off)?;
    // SAFETY: 위에서 자리·크기·모든 함수 칸이 이미지 안인 것을 확인한 표 (이미지는 풀지 않는다).
    let api: &'static UsbWifiApi = unsafe { &*(t as *const UsbWifiApi) };
    // SAFETY: 이름·장치 표가 이미지 안임을 위에서 확인
    let (name, ids) = unsafe { (core::str::from_utf8_unchecked(core::slice::from_raw_parts(api.name, api.name_len)), core::slice::from_raw_parts(api.ids, api.ids_len)) };
    Ok(LoadedUsbWifi { api, base: base as usize, image_size: info.image_size, abi, name, ids, relocs })
}

// ---------------------------------------------------------------- 호스트 다리

struct Cur {
    io: *mut (dyn UsbWifiIo + 'static),
    ctl: u32,
    bulk: u32,
    start_ms: u32,
    over: bool,
    denied: u32,
}

/// 블록 기록 줄을 받는 곳
pub type LogSink = fn(&[u8]);

/// 마지막 부름의 셈 (기록·시험용)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CallTally {
    pub ctl: u32,
    pub bulk: u32,
    pub over: bool,
    pub denied: u32,
}

/// 호스트 함수들이 되돌려 받는 상자 (`ctx` 가 이것을 가리킨다)
pub struct Bridge {
    cur: Cell<Option<Cur>>,
    fatal: Cell<bool>,
    last: Cell<CallTally>,
    /// 블록 기록 줄을 받을 곳 (없으면 버림)
    log: Cell<Option<LogSink>>,
    /// 호스트가 스스로 적은 실패 줄 수 (한 동글에 [`HOST_LOG_MAX`] 줄까지)
    nlog: Cell<u32>,
    /// 이 동글에 보낸 제어 요청 차례 번호 (호스트가 센다 — 블록이 센 것과 같아야 한다)
    seq: Cell<u32>,
    /// 마지막으로 잘 끝난 제어 요청 셋 (차례, 요청 형·번호·값·색인·길이, 자료 첫 4 바이트) — 실패 때 한 번 적는다
    okr: Cell<[OkReq; 3]>,
    okr_shown: Cell<bool>,
}

/// 잘 끝난 제어 요청 하나
#[derive(Clone, Copy, Default)]
struct OkReq {
    n: u32,
    rt: u8,
    req: u8,
    val: u16,
    idx: u16,
    len: u16,
    data: u32,
}

/// 호스트가 적는 USB 실패 줄의 최대 수 (기록이 넘치지 않게)
const HOST_LOG_MAX: u32 = 16;

/// 할당 없는 기록 한 줄
struct HLine {
    b: [u8; 200],
    n: usize,
}

impl core::fmt::Write for HLine {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let k = s.len().min(self.b.len() - self.n);
        self.b[self.n..self.n + k].copy_from_slice(&s.as_bytes()[..k]);
        self.n += k;
        Ok(())
    }
}

/// 호스트 다리의 실패 기록 줄 (`Bridge::note`). 시험판(`diag`)과 시험에서만 낸다 — 제품판 EFI 에 기록 글자가 남지 않게
macro_rules! hnote {
    ($b:expr, $($a:tt)*) => {
        if false {
            $b.note(format_args!($($a)*));
        }
    };
}

impl Bridge {
    /// 호스트 쪽 실패 한 줄 (블록 기록과 같은 곳으로)
    fn note(&self, a: core::fmt::Arguments<'_>) {
        let Some(f) = self.log.get() else { return };
        let n = self.nlog.get();
        if n >= HOST_LOG_MAX {
            return;
        }
        self.nlog.set(n + 1);
        let mut l = HLine { b: [0; 200], n: 0 };
        let _ = core::fmt::Write::write_fmt(&mut l, a);
        f(&l.b[..l.n]);
    }
}

/// 호스트 오류 값의 뜻 (기록용)
pub fn err_word(e: i32) -> &'static str {
    match e {
        USB_BUDGET => "budget",
        USB_FORBIDDEN => "forbidden",
        USB_NO_DEVICE => "no_device",
        e if e == USB_DEV_BASE - 0xFF => "timeout",
        e if e == USB_DEV_BASE - 6 => "stall",
        e if e == USB_DEV_BASE - 4 => "transaction",
        e if e <= USB_DEV_BASE => "xhci_cc",
        _ => "other",
    }
}

/// 제어 요청을 허락하는가: 제조사 요청(OUT 0x40·IN 0xC0, 장치 대상)만, 자료 64 바이트 이하. 표준 요청(주소·설정 바꾸기 등)은 막는다.
pub const fn ctl_allowed(req_type: u8, len: u16) -> bool {
    (req_type == 0x40 || req_type == 0xC0) && len as usize <= MAX_CTL_LEN
}

fn bridge<'a>(c: Ctx) -> &'a Bridge {
    // SAFETY: `UsbWifiBlock::open` 이 건 주소 — 블록이 살아 있는 동안 같은 자리
    unsafe { &*(c as *const Bridge) }
}

/// 손잡이를 꺼내 `f` 를 부르고 되돌려 놓는다 (없으면 `none`)
fn with_cur<R>(c: Ctx, none: R, f: impl FnOnce(&mut Cur, &mut dyn UsbWifiIo) -> R) -> R {
    let b = bridge(c);
    let Some(mut cur) = b.cur.take() else { return none };
    // SAFETY: `call` 이 건 손잡이 (이 부름이 끝나기 전에 거둔다)
    let io = unsafe { &mut *cur.io };
    let r = f(&mut cur, io);
    b.cur.set(Some(cur));
    r
}

fn wall_over(cur: &mut Cur, io: &mut dyn UsbWifiIo) -> bool {
    if io.ms().wrapping_sub(cur.start_ms) > MAX_WALL_MS {
        cur.over = true;
    }
    cur.over
}

extern "efiapi" fn h_ctl(c: Ctx, req_type: u8, req: u8, value: u16, index: u16, buf: *mut u8, len: u16, timeout_ms: u32) -> i32 {
    with_cur(c, USB_BUDGET, |cur, io| {
        if cur.over || wall_over(cur, io) {
            return USB_BUDGET;
        }
        if !ctl_allowed(req_type, len) || (len > 0 && buf.is_null()) {
            cur.denied += 1;
            return USB_FORBIDDEN;
        }
        if cur.ctl >= MAX_CTL {
            cur.over = true;
            return USB_BUDGET;
        }
        cur.ctl += 1;
        // SAFETY: 블록이 준 읽고 쓸 수 있는 `len` 바이트 (널이면 길이 0)
        let data: &mut [u8] = if len == 0 { &mut [] } else { unsafe { core::slice::from_raw_parts_mut(buf, usize::from(len)) } };
        let b = bridge(c);
        let seq = b.seq.get().wrapping_add(1);
        b.seq.set(seq);
        let t0 = io.ms();
        let r = io.ctl(req_type, req, value, index, data, timeout_ms.min(CTL_TIMEOUT_MS));
        let first4 = u32::from_le_bytes([data.first().copied().unwrap_or(0), data.get(1).copied().unwrap_or(0), data.get(2).copied().unwrap_or(0), data.get(3).copied().unwrap_or(0)]);
        if r < 0 {
            let dt = io.ms().wrapping_sub(t0);
            // 줄 하나는 로그에서 110 바이트에서 잘린다 — 짧게: #차례 요청형/번호/값/색인/길이 · xHCI 완료 코드(255 = 시간 초과, 6 = 막힘, 4 = 전송 오류) · 걸린 시간
            let cc = if r <= USB_DEV_BASE { USB_DEV_BASE - r } else { r };
            hnote!(b, "usbwifi.host #{seq} ctl FAIL {req_type:02X}/{req:02X}/{value:04X}/{index:04X}/{len} cc={cc} {} {dt}ms call_n={}", err_word(r), cur.ctl);
            if !b.okr_shown.replace(true) {
                for q in b.okr.get() {
                    hnote!(b, "usbwifi.host ok #{} {:02X}/{:02X}/{:04X}/{:04X}/{}={:08X}", q.n, q.rt, q.req, q.val, q.idx, q.len, q.data);
                }
            }
        } else {
            let o = b.okr.get();
            b.okr.set([o[1], o[2], OkReq { n: seq, rt: req_type, req, val: value, idx: index, len, data: first4 }]);
        }
        r
    })
}

extern "efiapi" fn h_bulk_out(c: Ctx, ep: u32, p: *const u8, len: usize, timeout_ms: u32) -> i32 {
    with_cur(c, USB_BUDGET, |cur, io| {
        if cur.over || wall_over(cur, io) {
            return USB_BUDGET;
        }
        if ep > MAX_OUT_EP || len == 0 || len > MAX_BULK_LEN || p.is_null() {
            cur.denied += 1;
            return USB_FORBIDDEN;
        }
        if cur.bulk >= MAX_BULK {
            cur.over = true;
            return USB_BUDGET;
        }
        cur.bulk += 1;
        // SAFETY: 블록이 준 `len` 바이트 (읽기만)
        let data = unsafe { core::slice::from_raw_parts(p, len) };
        let t0 = io.ms();
        let r = io.bulk_out(ep, data, timeout_ms.min(BULK_TIMEOUT_MS));
        if r < 0 {
            let dt = io.ms().wrapping_sub(t0);
            hnote!(bridge(c), "usbwifi.host bulk_out fail ep={ep} len={len} err={r} ({}) took={dt}ms", err_word(r));
        }
        r
    })
}

extern "efiapi" fn h_bulk_in(c: Ctx, ep: u32, out: *mut u8, cap: usize) -> i64 {
    with_cur(c, i64::from(USB_BUDGET), |cur, io| {
        if cur.over || wall_over(cur, io) {
            return i64::from(USB_BUDGET);
        }
        if ep > MAX_IN_EP || cap == 0 || out.is_null() {
            cur.denied += 1;
            return i64::from(USB_FORBIDDEN);
        }
        if cur.bulk >= MAX_BULK {
            cur.over = true;
            return i64::from(USB_BUDGET);
        }
        cur.bulk += 1;
        // SAFETY: 블록이 준 쓸 수 있는 `cap` 바이트
        let buf = unsafe { core::slice::from_raw_parts_mut(out, cap) };
        let r = io.bulk_in(ep, buf).min(cap as i64);
        if r < 0 {
            hnote!(bridge(c), "usbwifi.host bulk_in fail ep={ep} err={r} ({})", err_word(i32::try_from(r).unwrap_or(USB_BUDGET)));
        }
        r
    })
}

extern "efiapi" fn h_ms(c: Ctx) -> u32 {
    with_cur(c, 0, |_, io| io.ms())
}

extern "efiapi" fn h_delay_us(c: Ctx, us: u32) {
    with_cur(c, (), |cur, io| {
        if !cur.over {
            io.delay_us(us.min(MAX_DELAY_US));
        }
    })
}

extern "efiapi" fn h_log(c: Ctx, p: *const u8, len: usize) {
    let b = bridge(c);
    if let Some(f) = b.log.get()
        && !p.is_null()
        && len > 0
    {
        // SAFETY: 블록이 준 `len` 바이트 (읽기만, 256 바이트까지만 본다)
        f(unsafe { core::slice::from_raw_parts(p, len.min(256)) });
    }
}

extern "efiapi" fn h_fatal(c: Ctx, p: *const u8, len: usize) {
    h_log(c, p, len);
    bridge(c).fatal.set(true);
}

/// 올린 USB 무선 블록 하나. `open` 뒤에는 **자리가 바뀌면 안 된다** (블록이 호스트 표 주소를 기억한다) — `'static` 자리에 둔다.
pub struct UsbWifiBlock {
    api: &'static UsbWifiApi,
    host: UsbWifiHost,
    bridge: Bridge,
}

impl UsbWifiBlock {
    pub fn new(api: &'static UsbWifiApi, log: Option<LogSink>) -> Self {
        Self {
            api,
            host: UsbWifiHost {
                magic: HOST_MAGIC,
                abi_version: ABI_V1,
                size: core::mem::size_of::<UsbWifiHost>() as u32,
                _pad: 0,
                ctx: core::ptr::null_mut(),
                ctl: h_ctl,
                bulk_out: h_bulk_out,
                bulk_in: h_bulk_in,
                ms: h_ms,
                delay_us: h_delay_us,
                log: h_log,
                fatal: h_fatal,
                reserved: [0; 16],
            },
            bridge: Bridge { cur: Cell::new(None), fatal: Cell::new(false), last: Cell::new(CallTally::default()), log: Cell::new(log), nlog: Cell::new(0), seq: Cell::new(0), okr: Cell::new([OkReq::default(); 3]), okr_shown: Cell::new(false) },
        }
    }

    /// 블록에게 호스트 표·자료 파일을 건넨다 (장치는 아직 안 만짐). 0 이 아니면 블록이 거절 — 쓰지 않는다
    pub fn open(&'static mut self, files: &'static DrvFiles) -> Result<&'static UsbWifiBlock, i32> {
        self.host.ctx = &self.bridge as *const Bridge as Ctx;
        let r = (self.api.open)(&self.host, files);
        if r != 0 {
            return Err(r);
        }
        Ok(self)
    }

    pub fn api(&self) -> &'static UsbWifiApi {
        self.api
    }

    /// 블록 안에서 패닉이 났었나 (그 뒤로는 안 부른다)
    pub fn is_dead(&self) -> bool {
        self.bridge.fatal.get()
    }

    pub fn last(&self) -> CallTally {
        self.bridge.last.get()
    }

    /// 한 번 부르기: 예산을 걸고 `f` 를 부른 뒤 거둔다
    pub fn call<R>(&self, io: &mut dyn UsbWifiIo, f: impl FnOnce(&'static UsbWifiApi) -> R) -> R {
        // SAFETY: 이 부름이 끝나기 전에 아래에서 거둔다 — `io` 보다 오래 남지 않는다 (수명 지우기)
        let p: *mut (dyn UsbWifiIo + 'static) = unsafe { core::mem::transmute::<*mut dyn UsbWifiIo, *mut (dyn UsbWifiIo + 'static)>(io as *mut dyn UsbWifiIo) };
        let start_ms = io.ms();
        self.bridge.cur.set(Some(Cur { io: p, ctl: 0, bulk: 0, start_ms, over: false, denied: 0 }));
        let r = f(self.api);
        let cur = self.bridge.cur.take();
        if let Some(c) = cur.as_ref().filter(|c| c.over) {
            hnote!(self.bridge, "usbwifi.host budget over: ctl={} bulk={} ms={} (limits {} / {} / {} ms) - later requests in this call got -1", c.ctl, c.bulk, io.ms().wrapping_sub(c.start_ms), MAX_CTL, MAX_BULK, MAX_WALL_MS);
        }
        self.bridge.last.set(cur.map_or(CallTally { over: true, ..CallTally::default() }, |c| CallTally { ctl: c.ctl, bulk: c.bulk, over: c.over, denied: c.denied }));
        r
    }
}

// ---------------------------------------------------------------- BLOCK.INI 의 USB 칸
/// `BLOCK.INI` 글의 `Ids=` 에 `USB:vvvv:pppp` 가 몇 개인가 (셸이 USB 무선 블록 폴더를 가리는 데 — 옛 해석기 `ini::parse` 는 USB 칸을 버린다)
pub fn ini_usb_ids(text: &[u8]) -> usize {
    let mut n = 0;
    each_usb_id(text, &mut |_, _| n += 1);
    n
}

/// `BLOCK.INI` 글의 `Ids=` 가 이 USB 장치(`vid:pid`)를 맡나 (칸 수 제한 없음)
pub fn ini_serves_usb(text: &[u8], vid: u16, pid: u16) -> bool {
    let mut hit = false;
    each_usb_id(text, &mut |v, p| hit |= (v, p) == (vid, pid));
    hit
}

fn each_usb_id(text: &[u8], f: &mut dyn FnMut(u16, u16)) {
    let Ok(text) = core::str::from_utf8(text) else { return };
    let hex = |s: &str| u16::from_str_radix(s.trim(), 16).ok();
    for line in text.lines() {
        let Some((k, v)) = line.trim().split_once('=') else { continue };
        if !k.trim().eq_ignore_ascii_case("ids") {
            continue;
        }
        for it in v.split(',') {
            if let Some((head, rest)) = it.trim().split_once(':')
                && head.eq_ignore_ascii_case("USB")
                && let Some((a, b)) = rest.split_once(':')
                && let (Some(vid), Some(pid)) = (hex(a), hex(b))
            {
                f(vid, pid);
            }
        }
    }
}

// ---------------------------------------------------------------- WifiDev 바꾸개

/// USB 무선 블록을 `WifiDev` 로. USB 손잡이는 IO 코어가 걸음마다 [`Self::with_io`] 로 잠깐 건다.
pub struct UsbWifiDev {
    blk: &'static UsbWifiBlock,
    name: &'static str,
    io: Option<*mut (dyn UsbWifiIo + 'static)>,
    aps: ApList,
    ap_n: u32,
    ap_at: u32,
    /// 예산을 넘긴 부름 수 (기록용)
    pub over_n: u32,
}

impl UsbWifiDev {
    pub fn new(blk: &'static UsbWifiBlock, name: &'static str) -> Self {
        Self { blk, name, io: None, aps: ApList::new(), ap_n: 0, ap_at: 0, over_n: 0 }
    }

    pub fn block(&self) -> &'static UsbWifiBlock {
        self.blk
    }

    /// `io` 를 이 걸음 동안만 걸고 `f` 를 부른 뒤 거둔다 (IO 코어)
    pub fn with_io<R>(&mut self, io: &mut dyn UsbWifiIo, f: impl FnOnce(&mut Self) -> R) -> R {
        // SAFETY: 이 함수가 끝나기 전에 거둔다 — `io` 보다 오래 남지 않는다
        let p: *mut (dyn UsbWifiIo + 'static) = unsafe { core::mem::transmute::<*mut dyn UsbWifiIo, *mut (dyn UsbWifiIo + 'static)>(io as *mut dyn UsbWifiIo) };
        self.io = Some(p);
        let r = f(self);
        self.io = None;
        r
    }

    /// 켜기 시작 (`begin`, 장치를 만짐 — 손잡이가 있을 때만). 됐으면 `true`
    pub fn begin(&mut self) -> bool {
        self.usb(false, |a| {
            (a.begin)();
            true
        })
    }

    /// 손잡이가 걸려 있고 블록이 살아 있으면 예산을 걸고 부른다. 아니면 `none`
    fn usb<R>(&mut self, none: R, f: impl FnOnce(&'static UsbWifiApi) -> R) -> R {
        let Some(p) = self.io else { return none };
        if self.blk.is_dead() {
            return none;
        }
        // SAFETY: `with_io` 가 이 걸음 동안 건 손잡이
        let io = unsafe { &mut *p };
        let r = self.blk.call(io, f);
        if self.blk.last().over {
            self.over_n = self.over_n.saturating_add(1);
        }
        r
    }

    fn refresh(&mut self, now: u32) {
        if self.blk.is_dead() {
            return;
        }
        let api = self.blk.api();
        let n = (api.ap_count)();
        let gap = if (api.scanning)() != 0 { 100 } else { 500 };
        if n == self.ap_n && now.wrapping_sub(self.ap_at) < gap {
            return;
        }
        (self.ap_n, self.ap_at) = (n, now);
        self.aps.clear();
        let mut c = ApC::EMPTY;
        for i in 0..n {
            if (api.ap_get)(i, &mut c) != 0 {
                self.aps.add(&ap_from_c(&c));
            }
        }
    }
}

impl WifiDev for UsbWifiDev {
    fn name(&self) -> &'static str {
        self.name
    }
    fn mac(&self) -> [u8; 6] {
        let mut m = [0u8; 6];
        if !self.blk.is_dead() {
            (self.blk.api().mac)(m.as_mut_ptr());
        }
        m
    }
    fn poll(&mut self, now: u32) {
        self.usb((), |a| (a.poll)(now));
        self.refresh(now);
    }
    fn state(&self) -> DevState {
        if self.blk.is_dead() {
            return DevState::Failed(99);
        }
        dev_state((self.blk.api().state)())
    }
    fn scan_start(&mut self) -> bool {
        let ok = self.usb(false, |a| (a.scan_start)() != 0);
        if ok {
            self.aps.clear();
            self.ap_n = 0;
        }
        ok
    }
    fn scanning(&self) -> bool {
        !self.blk.is_dead() && (self.blk.api().scanning)() != 0
    }
    fn aps(&self) -> &ApList {
        &self.aps
    }
    fn assoc_start(&mut self, ap: &Ap, ssid: &[u8]) -> bool {
        let c = ap_to_c(ap);
        self.usb(false, |a| (a.assoc_start)(&c, ssid.as_ptr(), ssid.len()) != 0)
    }
    fn assoc_state(&self) -> AssocState {
        if self.blk.is_dead() {
            return AssocState::Failed(99);
        }
        match unpack((self.blk.api().assoc_state)()) {
            (AS_WORKING, _) => AssocState::Working,
            (AS_DONE, _) => AssocState::Done,
            (AS_FAILED, c) => AssocState::Failed(c),
            _ => AssocState::Idle,
        }
    }
    fn install_key(&mut self, k: &KeyInfo) -> bool {
        let c = KeyC { pairwise: u8::from(k.pairwise), idx: k.idx, len: k.len, cipher_ccmp: u8::from(k.cipher_ccmp), peer: k.peer, _pad: [0; 2], key: k.key };
        self.usb(false, |a| (a.install_key)(&c) != 0)
    }
    fn port_open(&mut self, open: bool) {
        self.usb((), |a| (a.port_open)(u32::from(open)))
    }
    fn disassoc(&mut self) {
        self.usb((), |a| (a.disassoc)())
    }
    fn tx_eth(&mut self, eth: &[u8]) -> bool {
        self.usb(false, |a| (a.tx_eth)(eth.as_ptr(), eth.len()) != 0)
    }
    fn rx_eth(&mut self, buf: &mut [u8]) -> usize {
        let cap = buf.len();
        let p = buf.as_mut_ptr();
        self.usb(0, |a| (a.rx_eth)(p, cap)).min(cap)
    }
    fn link_lost(&self) -> bool {
        !self.blk.is_dead() && (self.blk.api().link_lost)() != 0
    }
    fn link_note(&mut self, st: LinkState, ap: &Ap) {
        if self.blk.is_dead() {
            return;
        }
        let c = ap_to_c(ap);
        (self.blk.api().link_note)(crate::wifi::link_pack(st), &c)
    }
}


// made in Kim.T.W. 수정일 : 2026-12-27
//! X86MSX R 새 껍데기 — UEFI 앱 `x86msx-r` (S1a: 화면).
//!
//! 9.0.23 `uefi/main.c` `efi_main` 과 같은 순서: 감시 타이머 끔 → TSC 보정 → 기종 롬 읽기(부팅 볼륨
//! `\Machines\MSX - C-BIOS\`, 없으면 내장 C-BIOS) → GOP 모드 → 프레임 고리(TSC 마감 59.92 Hz).
//! S1b: 키 입력 — 펌웨어 키보드 드라이버를 떼고 PS/2(포트 60h)·USB 부트 키보드(펌웨어 UsbIo)를 직접 받아
//! 9.0.23 과 같은 키 처리(`shell::keys`·`input`·`keymap`)로 MSX 키 행렬을 만든다.
//! 메뉴가 아직 없으므로 F10(메뉴 키) = 끝내기(통계를 찍음). 설정 파일은 읽지도 쓰지도 않는다(배열 = 기본 0 한국).
#![no_std]
#![no_main]
// 셸의 unsafe 는 hal 안전 래퍼(`hal::place` 등)로 — 꼭 남는 곳만 항목·모듈에 `allow` 와 이유 (구조조정 P4 단계 4)
#![deny(unsafe_code)]

use bootvol::BootVol;
use core::ffi::c_void;
use core::fmt::Write;
use hal::BspToken;
use hal::uefi::{SystemTable, file::BootVolume, gop::Gop};
use msx_core::cart::Mapper;
use msx_core::msx::Ch;
use msx_core::msx::{self, Spec};
use msx_core::profile::Profile;
use shell::expkeep::Cell;
use shell::act::Act;
use shell::audio::{AudioOut, Writer};
use shell::keymap::{self, KL_KR};
use shell::keys::{Keyboard, UsbKbd};
use shell::lang::{self, S, tr};
use shell::pace::Pace;
use shell::perf::{Perf, Sec};
use shell::prof::{Prof, Zone};
use shell::screen::Screen;
use shell::settings::{self, Mixer, Settings};
use shell::win::Win;

mod arcio;
#[path = "bootlog_min.rs"]
mod bootlog;
mod bootvol;
mod drvboot;
mod capsave;
mod cartio;
mod copyjob;
mod extdev;
mod fwvol;
mod growio;
mod inputdev;
mod infopane;
mod pickio;
mod picklist;
mod pipejob;
mod recctl;
mod romio;
mod stsave;
/// 부팅 타이틀을 화면에 올리는 쪽 (그림 계산은 `shell::title`)
mod titleboot;
mod toolhost;
mod usbart;
mod usbdirect;
mod usbled;
mod usbmenu;
mod vhdboot;
use shell::{font, overlay};

/// 화면 확대 줄을 일꾼 코어와 나눠 그리는 풀 (UI-3 V-7, 9.0.23 8.0.23 `mpool`·`PRES_NCHUNK`). 일꾼이 없으면 메인 혼자 그린다(결과는 같음).
static POOL: rt_sched::Pool = rt_sched::Pool::new();
/// 보정한 TSC 초당 눈금 (Fork::clock_hz 가 프레임마다 읽으므로 한 번 재어 둔 값)
static TSC_HZ: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);
/// 포인터를 맨 위·오른쪽 끝에 대면 떠 오르는 도구 막대·미디어 판 (9.0.23 `ov_mouse`). 마스터님 뜻으로 끔 (2026-12-01) — 다시 켜려면 `true`
const OV_EDGE: bool = false;
/// 쓸 수 있는 처리기(코어) 수 — 시스템 보기 성능 표시용 (`boot_pool` 이 채움)
static CORES: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);

/// [`shell::screen::Par`] 를 풀로 (`on` = 일꾼이 하나라도 떴음)
struct PoolPar<'a> {
    t: &'a BspToken,
    on: bool,
}

/// 깨끗한 화면을 뒤 버퍼에 다시 깔아 올림 (창·메뉴·화면 저장 앞): 카트리지 자체 화면이 켜져 있으면 그 영상을, 아니면 MSX 를 (`scr.invalidate()` 뒤에 부름)
macro_rules! present_clean {
    ($scr:expr, $back:expr, $m:expr) => {{
        match msx::cart_view(&$m).filter(|c| c.active) {
            Some(c) => {
                $scr.invalidate();
                let _ = $scr.present_cart($back, &$m.dev.video.vdp, &c, &shell::screen::Serial);
            }
            None => {
                $scr.set_cart(false);
                let _ = $scr.present($back, &$m.dev.video.vdp, $m.dev.video.v9.as_ref());
            }
        }
    }};
}

impl shell::screen::Par for PoolPar<'_> {
    fn lanes(&self) -> usize {
        if self.on {
            1 + POOL.workers_active()
        } else {
            1
        }
    }
    fn each<T: Send>(&self, items: &mut [T], f: &(dyn Fn(usize, &mut T) + Sync)) {
        if self.on {
            POOL.par_each_mut(self.t, items, f);
        } else {
            for (i, it) in items.iter_mut().enumerate() {
                f(i, it);
            }
        }
    }
}

/// [`msx_core::msx::Fork`] 를 풀로: 기계 안의 무거운 일(MIDI 합성·영상 화면 변환)을 일꾼 코어에 맡겨 메인의 다른 일과 겹쳐 한다.
/// 일꾼이 없거나, 그 칸에 큰 스택을 못 줬으면 풀 대신 차례로 한다(결과는 같음). 칸마다 따로 준 큰 스택에서 돈다(`rt_sched::set_join_stack`).
/// 칸 0 = MIDI 합성, 칸 1 = 영상 화면 변환 — 합성이 칸 0 을 쥔 동안에도 영상은 칸 1 로 다른 일꾼에 나뉜다. 코어 셋 이상이면 `par` 로 여럿에 나눈다.
/// 칸 2 = MIDI 합성 둘째: 롬 음원 두 대(GS 계열 + MT-32)가 함께 무거울 때 코어가 셋 이상이면 둘째 음원을 다른 일꾼에 맡긴다.
struct PoolFork<'a> {
    t: &'a BspToken,
    /// 칸마다 큰 스택이 잡혔나 (안 잡힌 칸은 일꾼에 안 맡김)
    stack: [bool; JOIN_SLOTS],
}

impl msx_core::msx::Fork for PoolFork<'_> {
    fn join(&self, slot: usize, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut()) {
        if self.stack.get(slot).copied().unwrap_or(false) {
            // 시험판: 일꾼이 한 일 자체의 시간 (기다림과 나눠 보려고)
            POOL.join(self.t, slot, job, main);
        } else {
            job();
            main();
        }
    }
    fn lanes(&self) -> usize {
        1 + POOL.workers_active()
    }
    fn has_slot(&self, slot: usize) -> bool {
        self.stack.get(slot).copied().unwrap_or(false)
    }
    fn pair_open(&self) -> bool {
        // 앞 도우미가 다 나갔을 때만 다시 무장 (칸이 비었음 = 그 도우미는 끝남)
        if !self.stack.get(PAIR_SLOT).copied().unwrap_or(false) || !POOL.poll_job(self.t, PAIR_SLOT) {
            return false;
        }
        XP_PAIR.arm();
        if POOL.spawn_pair(self.t, PAIR_SLOT, &XP_PAIR) {
            true
        } else {
            XP_PAIR.close();
            false
        }
    }
    fn pair_rescue(&self) {
        XP_PAIR.rescue();
    }
    fn pair_close(&self) {
        XP_PAIR.close();
        POOL.cancel_job(self.t, PAIR_SLOT);
    }
    fn spawn(&self, slot: usize, job: &mut dyn msx_core::msx::Job) -> bool {
        // 기다리지 않고 일꾼에 맡김 (MSX 보호). 일꾼이 없거나 큰 스택이 없는 칸이면 못 맡김 → 부른 쪽이 이 코어에서
        self.stack.get(slot).copied().unwrap_or(false) && pipejob::spawn(&POOL, self.t, slot, job)
    }
    fn poll(&self, slot: usize) -> bool {
        POOL.poll_job(self.t, slot)
    }
    fn cancel(&self, slot: usize) -> bool {
        POOL.cancel_job(self.t, slot)
    }
    fn clock(&self) -> u64 {
        hal::time::tsc()
    }
    fn clock_hz(&self) -> u64 {
        TSC_HZ.load(core::sync::atomic::Ordering::Relaxed)
    }
    fn clock_fn(&self) -> Option<fn() -> u64> {
        Some(hal::time::tsc)
    }
    fn pair_helpers(&self) -> usize {
        XP_PAIR.helpers()
    }
    fn par(&self, jobs: &mut [&mut (dyn FnMut() + Send)]) {
        // 일 하나하나가 서로 다른 조각만 만진다(`msx_codec::mp4conv::split_rows`). 일꾼이 없으면 풀이 메인에서 차례로 한다
        POOL.par_each_mut(self.t, jobs, &|_, j| (**j)());
    }
}

/// 함께 하기 칸 수 (0 = MIDI 합성, 1 = 영상 화면 변환, 2 = MIDI 합성 둘째, 3 = 짝 도우미, 4 = 롬 음원 켜기 — `rt_sched::Pool::join` 의 칸과 같음)
const JOIN_SLOTS: usize = rt_sched::JOIN_SLOTS;
/// 함께 하기 칸마다 일꾼 코어가 쓰는 큰 스택 (MIDI 합성·영상 해독은 지역 변수가 커서 펌웨어가 준 작은 AP 스택으로는 모자랄 수 있음).
/// 영상 화면 변환의 줄 띠(두 띠까지가 이 스택에서 돎)는 18 KB 쯤 써서 128 KiB 면 넉넉하다. 칸 2 = MIDI 합성 둘째(MT-32·GM 쪽) 라 칸 0 과 같은 크기.
/// 칸 3 = 짝 도우미(XP 한 칩 + LSP 의 한 표본) 256 KiB. 칸 4 = 롬 음원 켜기 (XV-3080 켜는 시간표를 일꾼에서, `midiload::BOOT_SLOT`, 2026-12-13) — 렌더와 같은 512 KiB.
/// 칸 5 부터 = 도우미 자리 1.. ([`rt_sched::helper_slot`]) — 지금 음원은 한 대에 도우미 하나(자리 0 = 칸 3)까지만 써서 스택을 안 잡는다 (0 = 안 씀).
/// 셋 이상으로 나눌 수 있는 음원이 생기면 여기에 크기를 주고 `pair_open` 이 자리마다 띄운다
const JOIN_STACK: [usize; JOIN_SLOTS] = {
    let mut s = [0usize; JOIN_SLOTS];
    s[0] = 512 << 10;
    s[1] = 1 << 20;
    s[2] = 512 << 10;
    s[3] = 256 << 10;
    s[4] = 512 << 10;
    s
};
/// 짝 도우미 칸 (음원 한 대 안을 표본마다 둘로 나눌 때 — SC-8850 XP 두 칩, SC-8820·SC-88Pro 계열 LSP·XP 목소리)
const PAIR_SLOT: usize = 3;

/// 롬 음원 한 대 안을 표본마다 두 일꾼에 나누는 짝 ([`rt_sched::Pair`]) — SC-8850 은 XP 두 칩, SC-8820·SC-88Pro 계열은 앞 표본 LSP 와 XP 목소리 준비. 도우미는 [`PoolFork`] 의 `pair_open` 이 칸 [`PAIR_SLOT`] 에 맡긴다.
/// 도우미가 없으면(일꾼이 모자람·안 잡힘) 렌더하는 일꾼 혼자 차례로 한다 — 소리는 비트까지 같다 (`sc8850::par`)
static XP_PAIR: rt_sched::Pair = rt_sched::Pair::new();

/// SC-8850·SC-8820·SC-88Pro 계열 음원에 끼우는 [`msx_core::sc8850::par::ParRun`] — [`XP_PAIR`] 로 잇는다
struct XpPar;

impl msx_core::sc8850::par::ParRun for XpPar {
    fn par2(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut()) {
        XP_PAIR.par2(job, main);
    }
    fn begin(&self) {
        XP_PAIR.begin();
    }
    fn end(&self) {
        XP_PAIR.end();
    }
    fn helpers(&self) -> usize {
        XP_PAIR.helpers()
    }
    fn try_par(&self, jobs: &mut [&mut (dyn FnMut() + Send)], main: &mut dyn FnMut()) -> bool {
        // XV-3080: 두 XP 칩의 목소리·이은 DSP 를 표본마다 둘로 (DSP 는 서로 기다리므로 꼭 동시에 돌아야 함 — 도우미가 없으면 `false` 로 차례 길)
        XP_PAIR.try_par(jobs, main)
    }
}

static XP_PAR: XpPar = XpPar;

/// 이만큼(16 비트 눈금 위아래 폭, 약 -50 dBFS) 넘게 흔들리면 "소리가 난다" — 디스크 가속을 막는 기준
const LOUD_SPAN: i32 = 200;

/// 내장 C-BIOS (9.0.23 도 내장 대체를 가짐 — `kernel/cbios_embed.h`·`machine.c emb_read`)
static CBIOS_MAIN: &[u8] =
    include_bytes!("../data/cbios/cbios_main_msx1.rom");
static CBIOS_LOGO: &[u8] =
    include_bytes!("../data/cbios/cbios_logo_msx1.rom");
static CBIOS_CFG: &str = include_str!("../data/cbios/config.ini");
/// 기본 기종 (9.0.23 `FALLBACK_MACHINE`) — 부팅 볼륨에서 못 읽으면 내장본
const FALLBACK_MACHINE: &str = "MSX - C-BIOS";
// 시험용 표식 파일들 (시험판 전용 — 제품판은 설정 파일만 본다). S2b ② 부터는 설정 파일 `\x86msx.ini` — `shell::settings` — 가 먼저이고,
// 시험판에서는 그 파일에 없는 설정만 이것들을 본다(QEMU 시험 스크립트가 씀).
/// 쓰기 보호로 넣었을 때 알리는 글 (펌웨어 USB 길은 디스크·하드 이미지를 되돌려 쓰지 않음)
const WP_HINT: &str = "write-protected (the USB was not taken over)";
/// 기종 롬 자리 (9.0.23 `ROM_POOL`)
const ROM_POOL: usize = 1 << 20;
/// 큰 펌웨어 롬 자리 (9.0.23 `machine_big`, uefi\main.c:3175 4 MiB)
const FW_BIG: usize = 4 << 20;
/// config.ini 최대 (9.0.23 `cfg[65536]`)
const CFG_MAX: usize = 65536;
/// 시험용 카트리지 최대 크기 (9.0.23 `MSX_ROM_BIG` 16 MiB — ASCII16-X·Yamanooto·NEO·Flash-ROM SCC)
const CART_MAX: usize = 16 << 20;
/// Gfx9000 카트리지 롬 (FFh 16 KiB — 9.0.23 `v9_cart_insert`)
const GFX9000_ROM: usize = 16384;
/// 슬롯 A 특수 카트리지(HBI-55·RS-232C)가 깔고 앉는 빈 롬 크기
const SLOT_A_SPECIAL_ROM: usize = 16384;
/// 전체 해제(`A_EJECT_ALL`)가 비우는 카트리지 칸 수 — 9.0.23 은 `n < 5` (슬롯 1~5)만
const EJECT_ALL_SLOTS: usize = 5;
/// SCSI 하드디스크 이미지에서 바뀐 64 KiB 조각 표 (끝낼 때 USB 에 되돌려 씀)
/// Music Module 롬 최대 크기
const MUSIC_ROM_MAX: usize = 32768;
/// 프린터 출력 모음 (한 번에 USB 에 저장할 수 있는 크기 안)
/// 프린터 버퍼 (그림 인쇄는 금방 차므로 크게, 펌웨어 페이지에 잡음)
const PRN_MAX: usize = shell::prnwin::RAW_MAX / 2;

/// 우리 스택 크기 (펌웨어 스택은 작다)
const STACK: usize = 40 << 20;
/// 프레임당 Z80 클럭 (NTSC 262줄 × 228)
const FRAME_T: u64 = 59_736;
const Z80_HZ: u64 = 3_579_545;

struct Boot {
    t: BspToken,
    tsc_hz: u64,
}

/// 소리 백엔드 첫째: HDA 를 소리 출력 단계([`Writer`])에 잇는 어댑터
struct HdaDev<'a> {
    h: hal::hda::Hda,
    t: &'a BspToken,
}
impl AudioOut for HdaDev<'_> {
    fn raw_pos(&self) -> u32 {
        self.h.raw_pos()
    }
    fn running(&self) -> bool {
        self.h.running()
    }
    fn reopen(&mut self) -> bool {
        self.h.reopen(self.t)
    }
    fn digital(&self) -> bool {
        self.h.digital()
    }
    fn ring(&mut self) -> &mut [i16] {
        self.h.ring()
    }
    fn flush(&mut self, first: usize, count: usize) {
        self.h.flush(first, count);
    }
    fn poll(&mut self) {
        self.h.hp_poll(self.t);
    }
}

/// 소리 백엔드 둘째: USB 오디오. 장치는 IO 코어가 돌린다(`io_boot::AudioPort`). 링은 셸이 가지고, 쓴 프레임을 공유 링으로 옮기면
/// IO 코어가 1 ms 마다 TD 로 만들어 보낸다. 재생 위치는 IO 코어가 돌려준다.
struct UsbDev {
    port: io_boot::AudioPort,
    ring: &'static mut [i16],
}
impl AudioOut for UsbDev {
    fn raw_pos(&self) -> u32 {
        self.port.raw_pos()
    }
    fn running(&self) -> bool {
        self.port.running()
    }
    fn reopen(&mut self) -> bool {
        self.port.reopen()
    }
    fn digital(&self) -> bool {
        false
    }
    fn ring(&mut self) -> &mut [i16] {
        self.ring
    }
    fn flush(&mut self, first: usize, count: usize) {
        self.port.write(self.ring, first, count);
    }
    fn poll(&mut self) {
        self.port.beat(); // 프레임마다 "살아 있다" — 0.17 초 넘게 없으면 IO 코어가 소리를 0 으로
    }
}

/// 소리 백엔드 셋째: virtio-snd(QEMU·KVM 의 가상 소리). 쓰기·`poll` 마다 `service` 로 새 소리를 장치에 넘긴다(메인 코어, MMIO·메모리만).
/// 스트림은 열 때 멈춰 두고 첫 `poll`(= 첫 쓰기)에서 시작한다 — 쓰기 전(부팅 메뉴)에 굶은 시간을 호스트 소리 백엔드가 따라잡느라 처음에 빠르게 소비하지 않게.
struct VirtioDev {
    drv: hal::virtio_snd_pci::Driver,
    pci: hal::uefi::bus::PciDev,
    begun: bool,
}
impl AudioOut for VirtioDev {
    fn raw_pos(&self) -> u32 {
        self.drv.raw_pos()
    }
    fn running(&self) -> bool {
        self.drv.running()
    }
    fn reopen(&mut self) -> bool {
        self.begun = true;
        self.drv.reopen()
    }
    fn digital(&self) -> bool {
        false
    }
    fn ring(&mut self) -> &mut [i16] {
        self.drv.ring()
    }
    fn flush(&mut self, first: usize, count: usize) {
        self.drv.flush(first, count);
    }
    fn poll(&mut self) {
        if !self.begun {
            self.begun = true;
            let _ = self.drv.start(); // 첫 쓰기에서 스트림 시작 (VirtioDev 설명)
        }
        self.drv.poll();
    }
}

/// 열린 소리 백엔드들(부팅 때 HDA → USB audio → virtio-snd 차례로 처음 열린 것 + 뒤에 꽂힐 USB 소리 장치 자리, `shell::sndsel::Switch`).
/// 하나만 소리를 내고, USB 소리 장치가 꽂히고 빠지는 것·고른 출력에 따라 실행 중에 바뀐다 ([`snd_follow`]).
type SndDev<'a> = shell::sndsel::Switch<HdaDev<'a>, UsbDev, VirtioDev>;

/// USB 오디오를 연다: 부팅 USB 컨트롤러(IO 코어)에 재생 장치가 붙어 있어야 한다. 시작 협상은 IO 코어가 하고 여기서는 최대 3 초만 기다린다.
fn open_usb_audio(
    t: &BspToken,
    usbio: Option<&io_boot::Storage>,
    tsc_hz: u64,
) -> Result<UsbDev, shell::sndsel::Miss> {
    use shell::sndsel::Miss;
    let port = usbio
        .and_then(io_boot::Storage::audio_port)
        .ok_or(Miss::Absent)?;
    let ring = zeroed_slice::<i16>(t, shell::audio::RING_FRAMES as usize * 2)
        .ok_or(Miss::Failed("no memory"))?;
    if !port.start(&io_boot::clock_from_hz(tsc_hz), 3_000_000) {
        return Err(Miss::Failed("device did not start"));
    }
    Ok(UsbDev { port, ring })
}

/// virtio-snd 를 연다: PCI 에서 1AF4:1059 를 찾아 넘겨받고 스트림을 시작한다(실패하면 펌웨어에 돌려줌).
fn open_virtio_snd(t: &BspToken, tsc_hz: u64) -> Result<VirtioDev, shell::sndsel::Miss> {
    use hal::virtio_snd_pci::StartError;
    use shell::sndsel::Miss;
    let mut pcis: [Option<hal::uefi::bus::PciDev>; 256] = [None; 256];
    let n = hal::uefi::bus::pci_devices(t, &mut pcis);
    let pci = hal::virtio_snd_pci::find(&pcis[..n]).ok_or(Miss::Absent)?;
    match hal::virtio_snd_pci::start(t, pci, tsc_hz / 1_000_000) {
        Ok(mut drv) => {
            let _ = drv.stop(); // 첫 쓰기 때 시작 (VirtioDev 설명)
            Ok(VirtioDev {
                drv,
                pci,
                begun: false,
            })
        }
        Err(e) => Err(Miss::Failed(match e {
            StartError::NoCaps => "no usable virtio-pci capabilities",
            StartError::TakeOver(_) => "could not take over the device",
            StartError::NoDma | StartError::NoRing => "no memory",
            StartError::Init(_) => "init failed",
        })),
    }
}

/// 끝낼 때 소리 백엔드를 정리한다 (HDA: 링 비움 → 스트림·CORB/RIRB 정지 → PCI 복원 → CRST=0 / virtio-snd: 멈춤·RELEASE·리셋·DMA 반납·펌웨어에 돌려줌 /
/// USB 오디오: 요청만 — 스트림은 IO 코어가 끝날 때 멈춘다)
fn snd_shutdown(d: SndDev<'_>, t: &BspToken) {
    if let Some(mut h) = d.hda {
        h.h.shutdown(t);
    }
    if let Some(u) = d.usb {
        u.port.stop();
    }
    if let Some(v) = d.virtio {
        let _ = hal::virtio_snd_pci::finish(v.drv, t, &v.pci);
    }
}

/// USB 소리 장치 손잡이(꽂혀 있지 않아도 — IO 코어가 뒤에 꽂힐 자리를 들고 있을 때)와 셸 링. 시작은 하지 않는다(실행 중 전환이 IO 코어에 요청).
fn usb_audio_spare(t: &BspToken, usbio: Option<&io_boot::Storage>) -> Option<UsbDev> {
    let port = usbio.and_then(io_boot::Storage::audio_port_any)?;
    let ring = zeroed_slice::<i16>(t, shell::audio::RING_FRAMES as usize * 2)?;
    Some(UsbDev { port, ring })
}

/// 실행 중 소리 출력 따라가기 — 프레임마다·속성 창에서 부른다(원자 변수 몇 개만 읽음, 기다리지 않음).
/// - USB 소리 장치가 꽂히면 이름을 받아 목록에 보이게 하고, 고른 값이 "자동"·USB 면 **IO 코어에 시작만 요청**한다. 그동안은 HDA 가 계속 소리를 내고,
///   IO 코어가 협상을 끝내 돌기 시작하면 그때 넘어간다(앞 장치 링은 줄여 끄고, `Writer` 는 새 장치 위치에 맞춤).
/// - 빠지거나(IO 코어가 0.5 초마다 살핌) 다른 출력을 고르면 곧바로 HDA(없으면 virtio-snd)로 돌아가고, 필요 없는 USB 재생은 멈춤 요청.
/// - 코어가 하나인 PC(IO 코어 없음)는 USB 자리가 없어 아무 일도 안 한다.
///
/// 목록(있는 출력·소리 나는 곳)이 바뀌었으면 `true` (속성 창을 다시 그림).
fn snd_follow(sd: &mut Sound<'_>, w: &mut Writer, choice: u8) -> bool {
    use shell::sndsel::Kind;
    let Some(dev) = sd.dev.as_mut() else { return false };
    let before = (sd.present, dev.kind());
    let (usb_now, agen, running, starting) = dev.usb.as_ref().map_or((false, 0, false, false), |u| {
        (u.port.present(), u.port.attach_gen(), u.port.running(), u.port.starting())
    });
    if usb_now != sd.present.usb || (usb_now && agen != sd.usb_gen) {
        sd.present.usb = usb_now;
        if usb_now {
            sd.usb_gen = agen;
            if let Some(u) = dev.usb.as_ref() {
                let mut nm = [0u8; 32];
                let n = u.port.name(&mut nm);
                let (v, pd, _, _) = u.port.info();
                sd.usb_name.set("");
                match core::str::from_utf8(&nm[..n]) {
                    Ok(s) if !s.is_empty() => sd.usb_name.set(s),
                    _ => {
                        let _ = write!(sd.usb_name, "USB {v:04X}:{pd:04X}");
                    }
                }
                bootlog::diag_note(format_args!("sound: usb attached {v:04X}:{pd:04X} \"{}\" (AudioOut={choice})", sd.usb_name.as_str()));
            }
        } else {
            sd.usb_req = None;
            bootlog::diag_note(format_args!("sound: usb removed"));
        }
    }
    let want = shell::sndsel::want(choice, sd.present, dev.hda.is_some());
    // 돌던 USB 가 꺼짐(빠짐·고장): 더 기다리지 않고 바로 돌아감
    let usb_live = running && usb_now;
    match want {
        Some(Kind::Usb) if usb_live => {
            if dev.kind() != Kind::Usb {
                dev.switch_to(Kind::Usb);
                w.switched(false);
                sd.status = "snd: on (USB audio)";
                bootlog::diag_note(format_args!("sound: switch to USB audio \"{}\" (AudioOut={choice})", sd.usb_name.as_str()));
            } else if !sd.usb_live {
                w.switched(false); // 부팅 때부터 USB 만 있던 PC 에서 뒤에 꽂힌 장치가 돌기 시작
                bootlog::diag_note(format_args!("sound: USB audio started \"{}\"", sd.usb_name.as_str()));
            }
        }
        Some(Kind::Usb) => {
            // 아직 안 돎: 이 장치에 한 번만 시작 요청 (실패하면 다시 꽂을 때까지 HDA 로 계속)
            if !starting && sd.usb_req != Some(agen) {
                if let Some(u) = dev.usb.as_ref() {
                    u.port.request_start();
                }
                sd.usb_req = Some(agen);
                bootlog::diag_note(format_args!("sound: usb start requested (IO core)"));
            } else if !starting && sd.usb_fail != Some(agen) && dev.usb.as_ref().is_some_and(|u| u.port.failed()) {
                sd.usb_fail = Some(agen);
                bootlog::diag_note(format_args!("sound: usb start failed - staying on {}", dev.kind().name()));
            }
            // 쓰던 USB 가 멈췄는데 다른 장치가 있으면 그쪽으로 (다시 돌면 돌아옴)
            if dev.kind() == Kind::Usb && sd.usb_live {
                let back = if dev.hda.is_some() { Kind::Hda } else { Kind::Virtio };
                if dev.switch_to(back) {
                    w.switched(back == Kind::Hda && dev.hda.as_ref().is_some_and(|h| h.h.pos_estimated));
                    sd.status = "snd: on";
                    bootlog::diag_note(format_args!("sound: switch to {} (USB audio stopped)", back.name()));
                }
            }
        }
        Some(k) => {
            if dev.kind() != k && dev.switch_to(k) {
                w.switched(k == Kind::Hda && dev.hda.as_ref().is_some_and(|h| h.h.pos_estimated));
                sd.status = if k == Kind::Hda { "snd: on" } else { "snd: on (virtio-snd)" };
                bootlog::diag_note(format_args!(
                    "sound: switch to {} ({}, AudioOut={choice})",
                    k.name(),
                    if usb_now { "chosen" } else { "usb removed" }
                ));
            }
            if running && let Some(u) = dev.usb.as_ref() {
                u.port.stop(); // 고르지 않은 USB 는 멈춤 요청 (IO 코어가 끝점을 끔)
                sd.usb_req = None;
            }
        }
        None => {}
    }
    sd.usb_live = usb_live;
    before != (sd.present, dev.kind())
}

/// 믹서 값을 기계에 넣는다 (9.0.23 `mix_apply`: 채널마다 끔이면 0). 마스터는 소리 출력 단계(`Writer::write`)에서.
fn apply_mix(m: &mut msx::Msx<'_, ()>, mx: &Mixer) {
    for c in Ch::ALL {
        m.set_ch_vol(c, mx.ch_vol(c));
        m.set_ch_pan(c, mx.ch_pan(c)); // 9.0.23: 팬이 안 되는 채널은 0, 스테레오를 끄면 모두 0 (`m->stereo ? m->pan[c] : 0`)
    }
    // 꺼 둔 음원에 프로그램이 쓰면 알리도록 끔 상태를 알림, 카트리지 보조 PSG 끔
    let muted = Ch::ALL
        .iter()
        .filter(|&&c| mx.mute[c as usize])
        .fold(0, |a, &c| a | 1u32 << c as u32);
    m.set_snd_mute(muted, mx.psg2_mute);
}

/// 저장된 소리 탭 스위치를 기계에 (기종을 연 뒤·상태를 읽은 뒤 — 9.0.23 `snd_sw_apply`)
#[allow(clippy::too_many_arguments)]
fn snd_apply<'a>(
    t: &BspToken,
    tsc_hz: u64,
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    sx: &mut shell::cartctl::Specials<'a>,
    vol: Option<&mut dyn usbmenu::Vol>,
    mixer: &mut Mixer,
    cur: &mut Settings,
) {
    shell::sndsw::apply_saved(
        m,
        mixer,
        cur,
        &mut extdev::SwHost {
            t,
            vol,
            tsc_hz,
            sx,
            makoto_rom: None,
        },
    );
    apply_mix(&mut m.dev, mixer);
}

/// 짧은 글을 바이트 버퍼에 (`write!`)
struct Cursor<'b> {
    b: &'b mut [u8],
    n: usize,
}

impl core::fmt::Write for Cursor<'_> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        let e = self.n + s.len();
        self.b
            .get_mut(self.n..e)
            .ok_or(core::fmt::Error)?
            .copy_from_slice(s.as_bytes());
        self.n = e;
        Ok(())
    }
}

/// 화면 묶음 — 메인 고리의 화면 출력 쪽 변수(구조조정 P4 단계 5-2). 옛 지역 변수 `scr`·`mn`·`gop`·`back`·`direct`·`icons`·
/// `live_dirty`·`live_redraw`·`wn_shown`·`toast` 를 이름 그대로 필드로 옮겼다(동작 같음, 이름만 `disp.` 붙음).
struct Disp {
    /// 화면 맞추기 (못 찾으면 None)
    vsync: Option<VsyncNow>,
    /// MSX 화면 → 뒤 버퍼 합성기
    scr: Screen,
    /// 지금 GOP 모드
    mn: hal::uefi::gop::ModeNow,
    /// 화면 출력(GOP)
    gop: Gop,
    /// 뒤 버퍼 (BGRX/RGBX u32, `mn.w * mn.h`)
    back: &'static mut [u32],
    /// 화면 메모리로 바로 복사(WC 라 빠를 때) — 아니면 GOP Blt
    direct: bool,
    /// 상태 아이콘 띠
    icons: shell::status::Status,
    /// 창이 떠 있는 동안 화면에서 바뀐 곳(창을 다시 그린 뒤 함께 올림)
    live_dirty: Option<(u32, u32, u32, u32)>,
    /// 겹쳐 그린 동영상 그림의 번호 (`None` = 지금 겹친 것 없음)
    vid_seq: Option<u32>,
    /// 영상 보기 단계 (Q, [`shell::vidover::next_view`]), 지금 화면 전체로 나가는 중, 새 그림이 없는 동안 그대로 둔 프레임 수, 지난 프레임에 위에 알림 등이 있었음
    vid_view: u8,
    /// 이 영상에서 첫 Q 안내를 이미 보였음
    vid_hint: bool,
    full_shown: bool,
    full_hold: u32,
    full_over: bool,
    /// 그 사이 화면이 바뀌어 창을 다시 그려야 함
    live_redraw: bool,
    /// 지난번에 올린 팝업 창 자리 (x0, y0, x1, y1)
    pop_last: Option<(u32, u32, u32, u32)>,
    /// 바뀐 칸만 그리는 팝업([`Disp::paint_tiles`])이 그려 둔 창 자리 (없으면 다음엔 전부 그림)
    pop_tile: Option<(u32, u32, u32, u32)>,
    /// 그 창의 화소 사본 (뒤 버퍼와 같은 크기·자리, 처음 쓸 때 잡음) — MSX 화면이 창 밑에서 바뀌면 다시 그리지 않고 이것을 그 자리에만 다시 얹는다
    pop_save: &'static mut [u32],
    /// 지난번 알림 글이 창 위에 쓴 자리 (다음에 창 사본으로 되돌림)
    pop_toast: Option<(u32, u32, u32, u32)>,
    /// MSX 화면 위의 창에서 지난번에 화면에 올린 마우스 포인터 자리
    ptr_shown: Option<(u32, u32, u32, u32)>,
    /// 화면을 덮는 창 때문에 MSX 화면 그리기를 건너뛰었음 (다시 그릴 때 통째로)
    skipped: bool,
    /// 쓰기 실패 알림 띠가 화면에 올라가 있음 (`shell::wnote`)
    wn_shown: bool,
    /// 테이프가 도는 동안 화면에 올라가 있는 작은 카세트 (`shell::tapewin::draw_running`)
    tape_shown: bool,
    /// 화면 아래 알림 (몇 초)
    toast: Toast,
    /// 메뉴를 화면에 남긴 채 옆에 뜬 창이 있음 (메뉴 → 창 → Esc 로 닫으면 그 메뉴로)
    behind: Option<Behind>,
    /// 남긴 메뉴 칸들의 그림 (`Behind::rects` 차례대로, 처음 쓸 때 한 번만 잡음)
    behind_buf: Option<&'static mut [u32]>,
    /// 화면 도움말을 띄우기 전 그림 (처음 쓸 때 잡음)
    help_save: &'static mut [u32],
}

/// 사각형 `(x0, y0, x1, y1)`
type Rect4 = (u32, u32, u32, u32);

/// 메뉴를 지우지 않고 그 옆에 뜬 창 — 메뉴 칸들의 그림을 적어 두었다가, MSX 화면이 그 자리를 덮을 때마다 되돌려 메뉴가 안 지워지게 한다
struct Behind {
    /// 메뉴 칸(레일·기종판·열린 칸들)의 자리
    rects: [Rect4; 8],
    n: usize,
}

/// 적어 둔 메뉴 칸 그림 `buf` 중 `clip` 안쪽을 뒤 버퍼 `back`(폭 `w`)에 되돌린다
fn behind_copy(b: &Behind, buf: &[u32], back: &mut [u32], w: u32, clip: Rect4) {
    let mut off = 0usize;
    for &(x0, y0, x1, y1) in &b.rects[..b.n] {
        let rw = (x1 - x0) as usize;
        let (cx0, cy0, cx1, cy1) = (
            x0.max(clip.0),
            y0.max(clip.1),
            x1.min(clip.2),
            y1.min(clip.3),
        );
        if cx0 < cx1 && cy0 < cy1 {
            let n = (cx1 - cx0) as usize;
            for y in cy0..cy1 {
                let src = off + (y - y0) as usize * rw + (cx0 - x0) as usize;
                let dst = (y * w + cx0) as usize;
                if src + n <= buf.len() && dst + n <= back.len() {
                    back[dst..dst + n].copy_from_slice(&buf[src..src + n]);
                }
            }
        }
        off += rw * (y1 - y0) as usize;
    }
}

/// 옵션 부메뉴 따위에서 고르면 메뉴를 남긴 채 그 옆에 뜨는 창을 여는 동작
fn behind_popup_act(a: Act) -> bool {
    matches!(
        a,
        Act::ScEdit
            | Act::PropsEmu
            | Act::PropsVideo
            | Act::PropsEffects
            | Act::PropsSound
            | Act::PropsOutput
            | Act::PropsMidi
            | Act::PropsKb
            | Act::Camera
            | Act::NetWifi
            | Act::NetWired
            | Act::MidiMix
            | Act::MidiFront
            | Act::LineMix
            | Act::LangWin
            | Act::LangMenu
            | Act::MachineSel
            | Act::StateLoad
            | Act::Help
            | Act::About
    )
}

impl Disp {
    /// 메뉴 옆에 띄우는 방식을 끝낸다 (창 자리 보정도 끔)
    fn behind_off(&mut self) {
        if self.behind.take().is_some() {
            shell::browse_ui::popup_anchor(None);
        }
    }

    /// 뒤 버퍼의 사각형 `r`(x0, y0, x1, y1)을 화면에 올림 — 직접 복사 길이면 화면 메모리로, 아니면 GOP Blt
    fn blit(&mut self, t: &BspToken, r: (u32, u32, u32, u32)) {
        if self.direct {
            hal::uefi::gop::direct_copy(&self.mn, self.back, self.mn.w, r);
        } else {
            self.gop.blt(t, self.back, self.mn.w, r);
        }
    }

    /// [`blit`](Self::blit) 과 같되 화면과 다른 칸만
    fn show_changed(&mut self, t: &BspToken, r: (u32, u32, u32, u32)) {
        usbmenu::show_changed(t, &self.gop, &self.mn, self.direct, self.back, r);
    }

    /// 창이 그린 곳 `fresh` 와 그 사이 화면에서 바뀐 곳(`live_dirty`)을 합쳐 올리고 `live_dirty` 를 비움
    fn blit_dirty(&mut self, t: &BspToken, fresh: (u32, u32, u32, u32)) {
        let r = take_dirty(&mut self.live_dirty, fresh);
        self.blit(t, r);
        usbled::redraw(); // 방금 올린 그림이 USB 표시등을 덮었을 수 있다
    }

    /// 창 그리기 ([`shell::damage`]): `draw` 는 그린 `(x, y, w, h)` 를 돌려주고 두 번 불릴 수 있다. `pointer` = 마우스 포인터 `(x, y, 배율)`.
    /// 화면을 덮는 창이면 바뀐 곳만 그려 올리고, 아니면 그린 곳과 `live_dirty` 를 올린다.
    fn paint(
        &mut self,
        t: &BspToken,
        pointer: Option<(u32, u32, u32)>,
        mut draw: impl FnMut(&mut overlay::Canvas<'_>) -> (u32, u32, u32, u32),
    ) {
        let mut cv = overlay::Canvas {
            buf: &mut self.back[..(self.mn.w * self.mn.h) as usize],
            w: self.mn.w,
            h: self.mn.h,
            bgr: self.scr.bgr,
        };
        let mut r = (0, 0, 0, 0);
        shell::damage::win_reset();
        let rects = shell::damage::paint(&mut cv, |c| {
            r = draw(c);
            if let Some((x, y, sc)) = pointer
                && shell::damage::full()
            {
                shell::menubar::draw_pointer(c, x, y, sc);
            }
        });
        match rects {
            Some(rs) => {
                self.behind_off(); // 화면을 덮는 창(믹서 …)이면 메뉴 옆에 띄우는 방식은 끝
                self.pop_last = None;
                self.live_dirty = None; // 창이 화면을 다 덮음
                self.ptr_shown = None;
                for &q in rs.as_slice() {
                    self.blit(t, q);
                }
                usbled::redraw(); // 그리기 한 번에 한 번
            }
            None => {
                // MSX 화면 위의 창: 창 틀이 적은 자리만 올린다. 지난 창 자리가 이번 자리 밖으로 나가면(창이 작아짐) 다음 MSX 그리기가 화면을 통째로 다시
                let q = shell::damage::win_take().unwrap_or((r.0, r.1, r.0 + r.2, r.1 + r.3));
                if let Some(o) = self.pop_last
                    && (o.0 < q.0 || o.1 < q.1 || o.2 > q.2 || o.3 > q.3)
                {
                    self.scr.invalidate();
                }
                self.pop_last = Some(q);
                // 알림 글은 창 위에 (창이 가리면 저장됐는지 안 보임)
                let note = self.toast_over();
                self.blit_popup(t, q, pointer);
                if let Some(rc) = note {
                    self.blit(t, rc);
                }
            }
        }
    }

    /// MSX 화면 위에 뜬 창을 **바뀐 칸만** 그린다 (마스터님 약속: 움직이는 곳만 다시 그림, 2026-12-12).
    /// - 창 안 값이 바뀌었으면(`content`) 한 번 기록해 지난번과 다른 32×32 타일만 다시 그린다 ([`shell::damage::paint_tiles`]).
    /// - MSX 화면·알림 글이 창 밑에서 바뀐 곳은 창을 다시 그리지 않고 그려 둔 창 화소(`pop_save`)를 그 자리에만 다시 얹는다.
    /// - 화면에는 바뀐 곳만 올린다. 창 자리가 바뀌거나 처음이면 전부 그린다. 그림자처럼 MSX 화소 위에 섞는 창은 쓰지 말 것 ([`LiveView::tiles`])
    fn paint_tiles(
        &mut self,
        t: &BspToken,
        pointer: Option<(u32, u32, u32)>,
        content: bool,
        mut draw: impl FnMut(&mut overlay::Canvas<'_>) -> (u32, u32, u32, u32),
    ) {
        let (w, h) = (self.mn.w, self.mn.h);
        let n = (w * h) as usize;
        if self.pop_save.len() < n {
            let Some(b) = hal::uefi::alloc_u32(t, n, false) else {
                return self.paint(t, pointer, draw); // 사본 자리를 못 잡음: 예전처럼 통째로
            };
            self.pop_save = b;
            self.pop_tile = None;
        }
        // 1) 창 위에 다른 것이 쓴 곳 → 창 사본으로 되돌림 (복사만, 그리기 없음)
        let under = self.live_dirty.take();
        if let Some(q) = self.pop_tile {
            for d in [under, self.pop_toast.take()].into_iter().flatten() {
                if let Some(i) = rect_and(q, d) {
                    copy_rect(self.pop_save, self.back, w, i);
                }
            }
        }
        let mut up = under;
        // 2) 창 안 값이 바뀌었으면 바뀐 타일만 그림
        if content || self.pop_tile.is_none() {
            let mut cv = overlay::Canvas {
                buf: &mut self.back[..n],
                w,
                h,
                bgr: self.scr.bgr,
            };
            let first = self.pop_tile.is_none();
            let mut r = (0, 0, 0, 0);
            shell::damage::win_reset();
            let mut rects = shell::damage::paint_tiles(&mut cv, first, |c| r = draw(c));
            let q = shell::damage::win_take().unwrap_or((r.0, r.1, r.0 + r.2, r.1 + r.3));
            let same = self.pop_tile == Some(q);
            if !same && !first {
                // 창 자리가 바뀜: 지난 자리가 이번 자리 밖으로 나가면 MSX 화면을 통째로 다시, 이번 자리는 전부 그림
                if let Some(o) = self.pop_tile
                    && (o.0 < q.0 || o.1 < q.1 || o.2 > q.2 || o.3 > q.3)
                {
                    self.scr.invalidate();
                }
                rects = shell::damage::paint_tiles(&mut cv, true, |c| r = draw(c));
            }
            match rects {
                Some(rs) if same => {
                    for &d in rs.as_slice() {
                        if let Some(i) = rect_and(q, d) {
                            copy_rect(self.back, self.pop_save, w, i);
                            up = Some(take_dirty(&mut up, i));
                        }
                    }
                }
                _ => {
                    copy_rect(self.back, self.pop_save, w, q);
                    up = Some(take_dirty(&mut up, q));
                }
            }
            self.pop_tile = Some(q);
            self.pop_last = Some(q);
        }
        // 3) 알림 글은 창 위에 (다음엔 그 자리를 창 사본으로 되돌림 — 사라질 때까지 프레임마다 다시)
        let note = self.toast_over();
        if let (Some(rc), Some(q)) = (note, self.pop_tile)
            && rect_and(q, rc).is_some()
        {
            self.pop_toast = Some(rc);
            self.live_redraw = true;
        }
        self.blit_popup(t, up.unwrap_or((0, 0, 0, 0)), pointer);
        if let Some(rc) = note {
            self.blit(t, rc);
        }
    }

    /// 떠 있는 알림 글을 뒤 버퍼에 다시 얹고 그 자리를 돌려준다
    fn toast_over(&mut self) -> Option<Rect4> {
        let now = hal::time::tsc();
        if now >= self.toast.until {
            return None;
        }
        let life = self.toast.tsc_hz * 5 / 2;
        let left = (self.toast.until - now).min(life) * 1000 / life.max(1);
        let mut cv = overlay::Canvas {
            buf: &mut self.back[..(self.mn.w * self.mn.h) as usize],
            w: self.mn.w,
            h: self.mn.h,
            bgr: self.scr.bgr,
        };
        self.toast.shown = true;
        Some(self.toast.draw(&mut cv, left as u32))
    }

    /// MSX 화면 위에 뜬 창을 올림. 포인터는 창 밖 어디에나 갈 수 있으므로 뒤 버퍼에 잠깐 그려 올리고 곧바로 지운다 (뒤 버퍼에 자국이 남지 않음)
    fn blit_popup(
        &mut self,
        t: &BspToken,
        window: (u32, u32, u32, u32),
        pointer: Option<(u32, u32, u32)>,
    ) {
        const MAX_SC: u32 = 4;
        let mut under = [0u32; (11 * 16 * MAX_SC * MAX_SC) as usize];
        let (w, h) = (self.mn.w, self.mn.h);
        let at = pointer.map(|(x, y, sc)| {
            let sc = sc.clamp(1, MAX_SC);
            (
                (
                    x.min(w),
                    y.min(h),
                    (x + 11 * sc).min(w),
                    (y + 16 * sc).min(h),
                ),
                (x, y, sc),
            )
        });
        if let Some((q, (x, y, sc))) = at {
            let n = (q.2 - q.0) as usize;
            for (i, row) in (q.1..q.3).enumerate() {
                let from = (row * w + q.0) as usize;
                under[i * n..(i + 1) * n].copy_from_slice(&self.back[from..from + n]);
            }
            let mut cv = overlay::Canvas {
                buf: &mut self.back[..(w * h) as usize],
                w,
                h,
                bgr: self.scr.bgr,
            };
            shell::menubar::draw_pointer(&mut cv, x, y, sc);
        }
        // 창은 통째로 다시 그렸어도 화면에는 바뀐 칸만
        let r = take_dirty(&mut self.live_dirty, window);
        self.show_changed(t, r);
        usbled::redraw(); // 방금 올린 그림이 USB 표시등을 덮었을 수 있다
        let old = self.ptr_shown.take();
        if let Some((q, _)) = at {
            self.show_changed(t, q);
            self.ptr_shown = Some(q);
        }
        // 지난번 포인터 자리: 뒤 버퍼에는 포인터가 없으니 그대로 올리면 지워진다
        if let Some(o) = old {
            self.show_changed(t, o);
        }
        if let Some((q, _)) = at {
            let n = (q.2 - q.0) as usize;
            for (i, row) in (q.1..q.3).enumerate() {
                let to = (row * w + q.0) as usize;
                self.back[to..to + n].copy_from_slice(&under[i * n..(i + 1) * n]);
            }
        }
    }

    /// 뒤 버퍼 전체를 화면에 올림
    fn blit_all(&mut self, t: &BspToken) {
        self.blit(t, (0, 0, self.mn.w, self.mn.h));
    }
}

/// 입출력 연결 모음 — 구조조정 P4 5-A: 지역 변수 `fwv`·`hard`·`bhd`·`disk_sync`·`cap_scratch`·`usb_ejected` 를 묶음.
/// (넘겨받은 USB 저장소 `usbio` 는 여기 없고 `main_loop` 의 지역 변수 — 기계의 날 포인터(`usbdirect`·`img_sectors`)가 가리키는 자리라 옮겨지면 안 되고, 창이 `App` 과 따로 빌려야 함)
/// 펌웨어 볼륨(`fwv`)·IDE 하드(`hard`)·블록 하드(`bhd`)·디스크 저장 동기화(`disk_sync`)가 한 곳에 모여, 나중에 `App` 이 `&mut self` 하나로 빌린다.
struct IoLink {
    /// 펌웨어 길 볼륨 목록 (넘겨받기를 안 했거나 못 했을 때)
    fwv: Option<&'static mut fwvol::FwVols>,
    /// IDE 하드디스크 이미지
    hard: Option<usbmenu::HardDisk>,
    /// SCSI 용 블록 하드디스크
    bhd: Option<usbmenu::BlockHd>,
    /// 드라이브 A·B 디스크 이미지 저장 동기화
    disk_sync: Option<usbmenu::DiskSync>,
    /// 스크린샷·소리·영상 쓰기용 서비스 응답 자리
    cap_scratch: Option<&'static mut [u8]>,
    /// 도구 창 "USB 안전 제거" 로 뽑아도 된다고 표시한 볼륨 (비트 = 볼륨 번호, 옛 `toolhost::EJECTED`)
    usb_ejected: u32,
}

impl IoLink {
    fn new() -> Self {
        IoLink {
            fwv: None,
            hard: None,
            bhd: None,
            disk_sync: None,
            cap_scratch: None,
            usb_ejected: 0,
        }
    }
}

/// 입력 모음 — 구조조정 P4 5-A: 지역 변수 `kb`·`inp`·`remap`·`kbd16` 을 묶음.
/// 키보드(`kb`)·마우스/패드(`inp`)·사용자 키 배치(`remap`)·MSX 키 행렬(`kbd16`)이 한 곳에 모여, 나중에 `App` 이 `&mut self` 하나로 빌린다.
struct Ui {
    /// 기종 키보드 (단축키·눌림 상태·USB/PS2 입력)
    kb: Keyboard,
    /// 마우스(USB·PS/2·터치패드)·게임패드·키보드 조이스틱
    inp: inputdev::InputDevs,
    /// 사용자 키 배치 (9.0.23 KeyRemap)
    remap: [u8; 256],
    /// MSX 키 행렬 (행당 1 바이트, 0xFF = 안 눌림)
    kbd16: [u8; 16],
}

/// 카트리지·디스크·테이프 이름과 특수 카트리지 기록 모음 — 구조조정 P4 5-A: 지역 변수 `pick_name`·`pick_name_b`·`specials`·`tape_name`·`boot_sp`·`sram_rom`·`sram_special`·`sp_avail` 를 묶음.
/// 이 값들은 읽기 전용이 아니라 삽입·분리 때마다 고쳐진다. 부팅 길이 먼저 채우고 메인 고리 앞에서 한 번에 묶는다(매크로 위생 때문에 가장 앞 매크로 정의보다 앞에서).
struct Cart<'a> {
    /// USB 메뉴로 고른 디스크 A 이미지의 경로
    pick_name: [u8; io_svc::PATH_MAX],
    /// 지금 드라이브 B 에 든 이미지의 경로
    pick_name_b: [u8; io_svc::PATH_MAX],
    /// 슬롯마다 특수 카트리지 (뺄 때 장치 끄기 — 9.0.23 `cart_special`·`ext_eject_all`)
    specials: shell::cartctl::Specials<'a>,
    /// 테이프 이미지의 경로와 길이
    tape_name: ([u8; io_svc::PATH_MAX], usize),
    /// 시작 때 `Specials` 에 적지 않고 꽂은 특수 카트리지의 종류 (상태 머리의 9.0.23 저장 번호용)
    boot_sp: [i16; msx::CART_SLOTS],
    /// 슬롯마다 롬 파일 경로 (9.0.23 `cart_path[n]`)
    sram_rom: [([u8; io_svc::PATH_MAX], usize); msx::CART_SLOTS],
    /// 슬롯마다 특수 카트리지인지 (9.0.23 `cart_special[n]`)
    sram_special: [bool; msx::CART_SLOTS],
    /// 특수 카트리지 종류마다 롬 파일 있음(1)·없음(−1)·아직 안 잼(0) — 9.0.23 `sp_avail`
    sp_avail: [i8; 128],
    /// 지금 재는 중인 종류 (기다리지 않고 한 파일씩)
    sp_probe: extdev::SpProbe,
}

/// 소리 장치 모음 — 구조조정 P4 5-A: 지역 변수 `snd_dev`·`snd_status`·`snd_info` 를 묶음(`sd.dev` 꼴).
/// 부팅 때 HDA → USB audio → virtio-snd 차례로 열어 본 결과(장치·한 줄 상태·코덱 글)이고, 이후 프레임 고리는 같은 `AudioOut` 으로 쓴다.
struct Sound<'a> {
    /// 열린 소리 장치 (없으면 소리 없이 돈다)
    dev: Option<SndDev<'a>>,
    /// 이 PC 에 지금 있는 소리 출력 (속성 창 목록, [`snd_follow`] 가 USB 꽂힘을 고침)
    present: shell::sndsel::Present,
    /// USB 소리 장치: 본 꽂힘 차례 · 시작을 요청한 차례 · 시작이 실패한 차례 · 돌고 있었나 · 이름
    usb_gen: u32,
    usb_req: Option<u32>,
    usb_fail: Option<u32>,
    usb_live: bool,
    usb_name: shell::propwin::Txt<40>,
    /// 부팅 로그·About 창에 보일 한 줄 상태
    status: &'static str,
    /// 코덱 정보 글
    info: hal::hda::Info,
}

/// 메인 고리의 방식 (구조조정 P4 5-A `Mode`). 기계가 도는지(`Run`)·일시 정지인지(`Paused`)에 더해, 메뉴 막대·창이 떠 있는 동안(`Menu`·`Window`)과
/// 끝내는 중(`Quit`)을 나타낸다. 메뉴·창은 아직 `main_loop` 한 바퀴 안의 대기 고리(`live_wait`)로 돌므로, 그 고리에 들어갈 때 이 값을 바꿔 두고
/// 한 프레임의 UI 구간이 끝나기 전에 `leave_ui` 로 되돌린다. `Menu`·`Window` 는 그 앞의 일시 정지 여부를 함께 쥔다(기계를 돌릴지는 `paused()` 가 알려 줌).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// 기계가 돈다
    Run,
    /// 일시 정지 (9.0.23 `A_RUN_PAUSE`, 패드 Select·Pause 키·메뉴): 기계를 안 돌리고 소리는 끊는다
    Paused,
    /// 메뉴 막대가 떠 있다 (값 = 일시 정지 여부) — 기계·소리는 계속 돈다(§8-25)
    Menu(bool),
    /// 창이 떠 있다 (값 = 일시 정지 여부)
    Window(bool),
    /// 끝내는 중: 메인 고리를 나가 끝낼 때 정리로 간다
    Quit,
}

impl Mode {
    /// 일시 정지인가 (메뉴·창이 떠 있어도 그 앞의 값)
    fn paused(self) -> bool {
        matches!(self, Mode::Paused | Mode::Menu(true) | Mode::Window(true))
    }
    /// 같은 방식에서 일시 정지 여부만 바꿈 (메뉴·창이 떠 있으면 그 표시는 그대로)
    fn with_paused(self, p: bool) -> Mode {
        match self {
            Mode::Menu(_) => Mode::Menu(p),
            Mode::Window(_) => Mode::Window(p),
            Mode::Quit => Mode::Quit,
            _ if p => Mode::Paused,
            _ => Mode::Run,
        }
    }
    /// 일시 정지 ↔ 실행
    fn toggled(self) -> Mode {
        self.with_paused(!self.paused())
    }
    /// 메뉴 막대를 연다
    fn in_menu(self) -> Mode {
        if self == Mode::Quit {
            self
        } else {
            Mode::Menu(self.paused())
        }
    }
    /// 창을 연다 (메뉴에서 창으로 넘어갈 때도)
    fn in_window(self) -> Mode {
        if self == Mode::Quit {
            self
        } else {
            Mode::Window(self.paused())
        }
    }
    /// 대기 고리에 들어갈 때: 메뉴는 메뉴 그대로, 기계 방식이면 창으로
    fn waiting(self) -> Mode {
        match self {
            Mode::Run | Mode::Paused => self.in_window(),
            _ => self,
        }
    }
    /// 메뉴·창을 닫고 기계 방식으로 돌아온다
    fn leave_ui(self) -> Mode {
        match self {
            Mode::Menu(p) | Mode::Window(p) => {
                if p {
                    Mode::Paused
                } else {
                    Mode::Run
                }
            }
            _ => self,
        }
    }
}

/// 메인 고리의 남은 작은 상태 모음 — 구조조정 P4 5-A: 지역 변수 `joy_paused`(→ `mode`)·`rec_full`·`sram_ctl` 을 묶음.
struct Misc {
    /// 메인 고리의 방식 (일시 정지 여부)
    mode: Mode,
    /// 녹음·녹화 버퍼가 가득 참 (메인 고리가 저장하고 끝냄)
    rec_full: (bool, bool),
    /// 카트리지 SRAM·플래시·기종 펌웨어 SRAM 저장 제어 (USB 가 없거나 자리가 안 잡히면 `None`)
    sram_ctl: Option<cartio::SramCtl>,
    /// 9.0.23 `mix_apply` 의 `static int was_muted`: 마스터를 막 끈 순간을 알아봄 (0 으로 시작)
    midi_was_muted: bool,
    /// MSX 의 영상 기능 때문에 카메라를 켜 둘 마감 시각 (TSC, `video_in_step`)
    cam_until: u64,
    /// 슈퍼임포즈로 화면 전체에 마지막으로 얹은 카메라 장 번호
    cam_shown: u32,
    /// 소리 저장·영상 녹화를 시작한 프레임
    rec_wav_f: Option<u64>,
    rec_vid_f: Option<u64>,
}

/// 메뉴 막대·창이 프레임 사이에 기억하는 값 모음 — 구조조정 P4 5-A: 지역 변수 `menu_mem`·`menu_back`·`win_snap`·`ptr_*`·`vol_undo`·`muted_undo` 를 묶음.
struct MenuUi {
    /// 메뉴 막대 기억 (9.0.23 `mem_bar`·`recall_*` — F10 으로 다시 열면 직전 메뉴, 대조 점검 40번)
    mem: shell::menubar::MenuBar,
    /// 다음 프레임에 그대로 다시 열 메뉴 (keep 동작 뒤·창에서 Esc, 9.0.23 `dialog_back` 의 snap — 대조 점검 38·39번)
    back: Option<shell::menubar::MenuBar>,
    /// 이 시작에 유선 랜카드가 있는가 (`NetDrv::wired`) — 없으면 네트워크 메뉴에 유선 줄을 내지 않음
    wired_card: bool,
    /// 메뉴에서 연 창의 메뉴 (Esc 로 돌아갈 자리)
    snap: Option<shell::menubar::MenuBar>,
    /// PC 포인터 (메뉴·창 위)
    ptr_x: i32,
    ptr_y: i32,
    ptr_btn: u8,
    /// 창(믹서·파일 관리자) 위 포인터가 보이는가 — 창을 연 뒤 처음 움직이거나 누를 때부터
    wptr: bool,
    /// 메뉴·창이 떠 있는 동안 새로 눌린 패드 Start (메뉴를 닫음)
    pad_start: bool,
    /// LAlt+↑+↓ 같이 = 무음: 음량 키 앞의 음량·무음 (9.0.23 `vol_undo`·`muted_undo`, 대조 점검 36번)
    vol_undo: u8,
    muted_undo: bool,
    /// 슬롯 창으로 돌아갈 일: `(슬롯, 떠날 때의 그 슬롯 모양)` — 고르기 창·메뉴가 끝나면 다시 연다
    slot_back: Option<(u8, u32)>,
    /// 속성 창의 기종 줄에서 연 기종 고르기: 닫으면(고르지 않음) 속성 창으로 돌아옴. 팝업 뒤에 그릴 속성 창(창·값)을 들고 있음
    props_back: bool,
    props_hold: Option<(shell::propwin::PropWin, shell::propwin::Props)>,
    /// 슬롯 창을 처음 열 때의 모든 슬롯 모양 (Esc 때 달라졌으면 다시 시작)
    slot_base: [u32; msx::CART_SLOTS],
    /// 슬롯 창을 연 메뉴 (슬롯 창에서 Esc = 이 메뉴로. 단축키로 열었으면 없음)
    slot_menu: Option<shell::menubar::MenuBar>,
    /// 디스크 창으로 돌아갈 일: `(드라이브, 떠날 때의 그 드라이브 모양)` — 탐색기·꺼내기·최근 파일이 끝나면 다시 연다
    disk_back: Option<(u8, u32)>,
    /// 디스크 창에서 다음 디스크로 바꾸러 나감 (드라이브) — 바꾼 뒤 다시 열어 새 장이 보관함에서 나와 들어가는 데부터
    disk_next: Option<u8>,
    /// 디스크 창을 연 메뉴 (Esc = 이 메뉴로)
    disk_menu: Option<shell::menubar::MenuBar>,
    /// 하드 디스크 창으로 돌아갈 일: `(칸 0~7, 떠날 때의 모든 칸 모양)` — 파일 고르기·꺼내기가 끝나면 다시 연다
    hard_back: Option<(u8, u32)>,
    /// 하드 디스크 창을 연 메뉴 (Esc = 이 메뉴로)
    hard_menu: Option<shell::menubar::MenuBar>,
    /// 카세트 창으로 돌아갈 일: 떠날 때의 테이프 모양 — 탐색기·최근 파일이 끝나면 다시 열어 바뀌었으면 넣는 움직임
    tape_back: Option<u32>,
    /// 카세트 창을 연 메뉴 (Esc = 이 메뉴로)
    tape_menu: Option<shell::menubar::MenuBar>,
    /// MIDI 전면창으로 돌아갈 일 — 파일 고르기가 끝나면 다시 연다
    front_back: bool,
    /// 하드 디스크 창을 메뉴에서 처음 열 때의 모든 칸 모양 — Esc 로 닫을 때 달라졌으면 MSX 를 다시 시작한다
    hard_sig0: Option<u32>,
    /// 넣을 때 이미지 안을 읽어 안 DOS 종류: 마스터·슬레이브 `(hdprobe 종류, Nextor 큰 버전)` — 하드 디스크 창이 보여 줌
    hard_dos: [(u8, u8); 2],
    /// 하드 디스크 창에서 꺼낸 일 — `HdResetEject` 가 켜져 있어도 이번엔 다시 시작하지 않음
    quiet_eject: bool,
    /// 창이 받은 단축키 — 다음 프레임에 할 일 (9.0.23 `key_event`: 창의 키보다 단축키가 먼저)
    hot: Option<Act>,
    /// 그 단축키 일이 끝나면 다시 열 창(직전 일)과 그 창을 연 메뉴 (9.0.23 `ui_ret_save`·`ui_ret_restore`)
    ret: Option<Act>,
    ret_snap: Option<shell::menubar::MenuBar>,
    /// 왼쪽 위 구석: (포인터가 들어온 TSC — 0 = 밖, 켜짐 = 구석을 벗어났다 다시 들어올 수 있음) — 0.3 초 머물면 메뉴
    corner: (u64, bool),
}

impl MenuUi {
    /// MSX 가 리셋됨: 열려 있던 메뉴·창으로 돌아가지 않는다 (어느 길의 리셋이든 모두 닫힌 채 MSX 화면)
    fn close_all(&mut self) {
        (self.back, self.snap, self.ret, self.ret_snap) = (None, None, None, None);
        (self.slot_back, self.slot_menu) = (None, None);
        (self.disk_back, self.disk_next, self.disk_menu) = (None, None, None);
        (self.hard_back, self.hard_menu, self.hard_sig0) = (None, None, None);
        (self.tape_back, self.tape_menu) = (None, None);
        (self.props_back, self.props_hold) = (false, None);
        self.front_back = false;
    }

    /// 창이 단축키를 받았으면 다음 프레임 일로 넘긴다 — `true` = 창을 닫음. `own` = 이 창을 연 동작 (같은 단축키면 Esc 처럼 닫기만),
    /// `slot` = 돌아갈 메뉴가 `slot_menu` 에 있음. F10 = 모두 닫고 메뉴 (돌아갈 창 없음), 그 밖 = 그 일이 끝나면 이 창으로
    fn hot_from(&mut self, mk: &mut MenuKeys, own: Option<Act>, slot: bool) -> bool {
        let Some(h) = mk.hot_act.take() else {
            return false;
        };
        if Some(h) != own {
            self.hot = Some(h);
            let back = if slot {
                self.slot_menu.take()
            } else {
                self.snap.take()
            };
            (self.ret, self.ret_snap) = if h == Act::Menu {
                (None, None)
            } else {
                (own, back)
            };
        }
        true
    }
}

/// "삽입·분리 뒤 다시 시작" 설정 모음 — 구조조정 P4 5-A: 지역 변수 `reset_after_cart`·`reset_after_disk`·`hd_reset_ins`·`hd_reset_eject`·`vhd_reset_ins` 를 묶음.
/// 9.0.23 `ResetAfterInsert`·`DiskResetAfterInsert`·`HdResetInsert`·`HdResetEject`·`VhdResetInsert` 와 같은 뜻(기본값은 만드는 자리에서 설정 파일 값으로).
struct Reset {
    /// 카트리지 삽입 뒤 다시 시작 (기본 켜짐)
    after_cart: bool,
    /// 디스크 삽입 뒤 다시 시작 (기본 꺼짐)
    after_disk: bool,
    /// 하드 디스크 삽입 뒤 다시 시작 (기본 켜짐)
    hd_ins: bool,
    /// 하드 디스크를 꺼낸 뒤 다시 시작 (기본 꺼짐)
    hd_eject: bool,
    /// 가상 하드 연결·연결 끊기 뒤 다시 시작 (기본 켜짐, 실행 중 연결 창이 생기면 그 길이 씀)
    vhd_ins: bool,
}

impl Reset {
    /// `sync_cur` 에 넘기는 차례(카트리지·디스크·하드 삽입·하드 꺼냄·가상 하드)의 묶음
    fn flags(&self) -> (bool, bool, bool, bool, bool) {
        (
            self.after_cart,
            self.after_disk,
            self.hd_ins,
            self.hd_eject,
            self.vhd_ins,
        )
    }
}

/// 메인 고리의 앱 — 구조조정 P4 5-A: 기계(`m`)와 지금까지 만든 묶음(`rec`·`pace`·`disp`·`audio`·`link`·`hid`·`prn`·`reset`·`cs`·`sd`·`misc`)을
/// 한 구조체로 모은 것. 메인 고리 안에서는 `app.m`·`app.pace` 꼴로 쓰고, 창이 뜬 동안 기계를 돌리는 닫힘은 `app` 하나에서 필드를 갈라(`app.disp.back`·`app.pace.target`
/// 등) 빌린다(edition 2024 닫힘 분리 캡처). 매크로 메서드화·`Mode` 는 이 구조체 위에서 이어 간다 — 부팅 앞쪽 2,000 줄은 아직 지역 변수 그대로다(`App::boot` 로 옮기기는 다음 순서).
struct App<'a> {
    /// MSX 기계
    m: msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    /// 녹음·녹화 제어
    rec: recctl::Rec,
    /// 박자·속도·통계
    pace: Pace,
    /// 화면 묶음
    disp: Disp,
    /// 소리 묶음
    audio: shell::audio::Audio,
    /// 입출력 연결 묶음
    link: IoLink,
    /// 입력 묶음
    hid: Ui,
    /// 프린터 묶음
    prn: Prn,
    /// 삽입·분리 뒤 다시 시작 설정
    reset: Reset,
    /// 카트리지·디스크·테이프 이름 묶음
    cs: Cart<'a>,
    /// 소리 장치 묶음
    sd: Sound<'a>,
    /// 남은 작은 상태 묶음
    misc: Misc,
    /// 메뉴 막대·창이 프레임 사이에 기억하는 값 묶음
    menu: MenuUi,
    /// 이번 프레임의 USB 고르기 창 일 묶음
    want: Want,
    /// 상태 아이콘이 연결 상태(NET_STATE)만 읽는 네트워크 손잡이 (D 묶음, 네트워크 카트리지가 없으면 `None`)
    net_icon: Option<io_boot::NetProxy>,
    /// 떠 있는 도구 막대·미디어 판 (포인터를 위끝·오른쪽 끝으로 올리면 나타남)
    ov: shell::ovbar::Ov,
    ovd: shell::ovbar::Drawn,
    /// 지난 프레임의 포인터 단추 (새로 눌림을 가림)
    ov_btn: u8,
    /// USB 그림 풀이 자리 (키보드 도안)
    pics: Option<PicBufs>,
    /// 입력 장치 창의 조이스틱·마우스 그림: 부팅 때([`input_art_boot`]) 화면 크기 `in_key` 에 맞춰 줄여 둔 것
    in_art: shell::inputwin::InArt,
    in_store: &'static [u8],
    in_key: (u32, u32),
    /// 막대·판에서 누른 동작 (메인 고리가 받아 처리)
    ov_act: Option<Act>,
    /// 미디어 판 카드마다 (넣기, 꺼내기) 동작
    ov_card: [(Act, Act); 14],
    /// 뒤에서 쓰는 상태 저장 (처음 저장할 때 버퍼를 잡음)
    stsave: Option<stsave::StSave>,
    /// 만들고 있는 화면 저장 ([`App::shot_step`])
    shot: Option<ShotJob>,
    /// 저장이 끝나길 기다리는 상태 저장·불러오기 단축키
    st_queued: Option<Act>,
    /// 불러올 상태 파일 (불러오기 창·빠른 불러오기가 남기고 메인 고리가 처리 — 매체를 다시 꽂는 데 메인 고리의 것들이 필요)
    st_load: Option<shell::stfile::Path>,
    /// 소리 탭에서 켠 MoonSound·Makoto 의 롬을 뒤에서 읽는 일 (`romio`)
    romjob: romio::Job,
    /// 도구 창의 파일 복사가 펌웨어 길에서 쓰는 자리 (`copyjob`, 처음 쓸 때 잡음)
    copy_area: Option<&'static mut [u8]>,
    /// USB 늘리기(`growio`)가 쓰는 메모리 (처음 창을 열 때 잡음)
    grow_mem: Option<&'static mut [u8]>,
    /// USB 늘리기가 끝나 PC 를 다시 시작해야 함 (닫힌 뒤 메인 고리가 처리)
    grow_reboot: bool,
    /// 이번 부팅이 쓴 VDP 종류 설정 (`VdpKind`) — 설정이 이것과 달라지면 옵션 창을 닫을 때 기종을 다시 시작 (2026-12-20)
    vdp_boot: u8,
    /// 고칠 수 있게 읽어 둔 게임 DB (`msxromdb.xml`, 길이) — 처음 고치거나 창을 열 때
    gamedb: Option<(&'static mut [u8], usize)>,
    /// 자동으로 더한 게임이 있어 `gamedb` 를 USB 에 써야 함 (걸린 저장이 없을 때 [`App::db_flush`])
    gamedb_dirty: bool,
    /// 그 일이 끝나 장치를 켠 결과 (true = 켜짐) — 속성 창이 가져가 다시 그림
    rom_done: Option<bool>,
    /// IDE 하드의 (지금까지 접근한 섹터 수, 마지막으로 늘어난 때의 TSC)
    hd_act: (u32, u64),
    /// 소프트웨어 MIDI 음원·기계 구성·롬 읽기 묶음
    midi: MidiUi,
    /// 프레임 구간별 시간 계측 (시스템 보기·부팅 기록이 읽음)
    perf: Perf,
    /// 프레임 프로파일러 (시험판 전용 — 제품판은 크기 0 의 빈 값)
    prof: Prof,
    /// 지금 설정 (자동 저장·창의 "설정 저장"이 통째로 씀)
    cur: Settings,
    /// 저장한 공유기 자동 접속과 그것이 쓰는 무선 손잡이
    wifi_auto: shell::wifiwin::WifiAuto,
    wifi_bg: Option<io_boot::NetProxy>,
    /// 자동 접속을 잠깐 멈춤 (창에서 직접 고르는 중·창에서 끈 직후)
    wifi_hold: bool,
}

/// `App` 밖 지역 변수를 빌려 `App::emu_frame`·`App::live_tick` 에 넘기는 묶음 (메인 고리의 `frame_env!` 가 부를 때마다 만듦).
/// `App` 필드로 옮기지 못한 값들 — 기종 정보·카트리지 종류 플래그 — 이다 (`midi_was_muted`·`rec_*_f`·`net_up` 은 `App` 으로 옮김).
struct FrameEnv<'e> {
    t: &'e BspToken,
    tsc_hz: u64,
    /// 시작 때의 TSC (`ms` 계산)
    t_start: u64,
    /// 화면 효과를 줄 나눠 그리는 풀
    par: &'e PoolPar<'e>,
    name: &'static str,
    /// 기종이 turbo R(S1990)인가
    turbo_r: bool,
    /// 드라이브 A·B 에 든 이미지의 경로 길이(0 = 없음)
    len: (usize, usize),
    /// 슬롯 A 에 특수 카트리지가 꽂혀 있는가 (옆 아이콘 `rom_game` 판단)
    special_a: bool,
    gfx9000: bool,
}

/// 무선 창에서 접속한 공유기·암호 (SSID, 길이, 암호, 길이)
type WifiLogin = ([u8; 32], usize, [u8; 64], usize);

/// 창 안 대기(`App::live_wait`·`ask_window`·`vhd_notice_window`)가 쓰는 `main_loop` 지역 값 (메인 고리의 `live_wait` 등이 부를 때마다 빌려 만듦)
struct LiveLoc<'l, 'e> {
    usbio: &'l mut Option<io_boot::Storage>,
    set_scratch: &'l mut Option<&'static mut [u8]>,
    env: FrameEnv<'e>,
}

/// 가상 하드·하드 이미지 잇기·끊기 메서드(`App::hd_connect`·`hd2_connect`·`vhd_remount_now`·`vhd_connect_apply`·`vhd_disconnect`·`vhd_notice_finish`·`vhd_job_finish`)가 쓰는 `main_loop` 지역 값 (부를 때마다 빌려 만듦, 옛 매크로가 직접 쓰던 값들)
struct VhdLoc<'v> {
    ini: &'v mut Settings,
    usbio: &'v mut Option<io_boot::Storage>,
    hd2_cur: &'v mut shell::envrec::CStr<{ shell::envrec::HD_PATH }>,
    media: &'v mut shell::stfile::Media,
    rt_bufs: &'v mut Option<(&'static mut [u8], &'static mut [u8])>,
    vhd_on: &'v mut bool,
    fw_host_p: &'v mut Option<*mut fwvol::FwUsbHost>,
    vn_mask: &'v mut u8,
    vn_shown: u8,
    scsi_hd: bool,
    disk_write: bool,
    name: &'static str,
}

/// 가상 하드 폴더 고르기 창의 결과로 USB 를 놓은 뒤 할 일: (드라이브 0~5, 연결 끊기인가, 하드용 카트리지가 없어 열어야 할 고르기 창의 NEXTOR.SYS 버전)
type VhdJob = (usize, bool, Option<u8>);

/// 이번 프레임에 열 메뉴·창의 종류 — `main_loop` 가 한 곳에서 정해 `App::win_dispatch` 에 넘긴다 (값은 `Copy`: 종류 + 작은 인자만. 빌린 참조·닫힘·큰 `MenuBar` 는 담지 않음)
#[derive(Clone, Copy, PartialEq)]
enum UiRun {
    /// 열 것 없음 — 기계만 돈다
    Idle,
    /// F10·패드 Start 로 메뉴 막대를 새로 연다
    Menu,
    /// 메뉴를 둔 채 한 동작·메뉴에서 연 창을 닫은 뒤: 그 메뉴 상태 그대로 다시 연다 (상태 `MenuBar` 는 크므로 `reopen` 인자로)
    Reopen,
    /// 단축키·메뉴에서 고른 동작이 여는 창 (`Win::of_act`)
    Win(Win),
}

/// `App::win_dispatch` 가 한 바퀴 동안 이어 쓰는 값 (옛 `main_loop` 지역 값 `run`·`choice`·`win_back`·`mk`·`sc`)
struct UiRunVals {
    /// 단축키·메뉴에서 고른 동작 (창 블록이 "열기 >" 로 바꾸기도 하고, 끝난 뒤 동작 처리가 받음)
    run: Option<Act>,
    /// 지금 열 창 (`run` 이 창을 여는 동작이면 그 창)
    choice: Option<Win>,
    /// 메뉴에서 연 창을 Esc·닫기로 나감 (9.0.23 `dialog_back`) — 상태 슬롯을 골라 끝낸 것은 아님 (`dialog_done`)
    win_back: bool,
    mk: MenuKeys,
    sc: u32,
}

/// `App::diag_text` 용 `DiagEnv` 를 만드는 읽기 전용 지역 값 (`win_dispatch` 를 부를 때의 값)
struct DiagConst {
    disk_write: bool,
    ps2: (bool, u32),
    n_usb: usize,
    mkbd: u8,
    b2c: Option<u8>,
    key_layout: u8,
    mm_w: u32,
    mm_h: u32,
    blt_us: u64,
    copy_us: u64,
    wc_pages: u64,
    scsi: Option<u8>,
}

/// `App::win_dispatch` 가 쓰는 `main_loop` 지역 값 묶음 (창 블록 11 곳이 같이 씀 — 부를 때마다 빌려 만듦)
struct UiLoc<'l, 'e, 'p> {
    live: LiveLoc<'l, 'e>,
    pers: &'l mut usbmenu::Persist,
    st_buf: &'l mut Option<(&'static mut [u8], &'static mut [u8])>,
    st_log: &'l mut [(&'static str, u64, u16); 8],
    st_log_n: &'l mut usize,
    about_mem: &'l mut Option<(&'static mut [u8], &'static mut [shell::helpview::WLine])>,
    diag_buf: &'l mut [u8; 16384],
    midi_mix: &'l mut shell::midimix::MidiMixWin,
    video: &'l mut shell::fx::Video,
    spec: &'l mut Spec<'p>,
    media: &'l mut shell::stfile::Media,
    slot_exp: &'l mut u8,
    slot_expanded: &'l mut bool,
    hd2_cur: &'l shell::envrec::CStr<{ shell::envrec::HD_PATH }>,
    ini: &'l Settings,
    tape_port: bool,
    native_sub: [i32; 4],
    vid_outs: u8,
    dg: DiagConst,
    /// 확장기의 카트리지를 다시 꽂을 때 쓰는 자리
    cart_buf: &'l mut [u8],
    rt_bufs: &'l mut Option<(&'static mut [u8], &'static mut [u8])>,
    rt_dbs: &'l mut Option<cartio::LoadedDbs>,
    vhd_on: &'l mut bool,
    fw_host_p: &'l mut Option<*mut fwvol::FwUsbHost>,
}

/// `App::diag_text` 가 읽는 `App` 밖 지역 값 (메인 고리의 `diag_env!` 가 부를 때마다 만듦). 모두 읽기 전용 — `media` 만 상태 머리 칸을 채워 쓴다.
struct DiagEnv<'d> {
    tsc_hz: u64,
    t_start: u64,
    name: &'static str,
    profile: &'d Profile<'d>,
    disk_write: bool,
    /// PS/2 (8042 있음, 뗀 펌웨어 드라이버 수)
    ps2: (bool, u32),
    n_usb: usize,
    mkbd: u8,
    b2c: Option<u8>,
    key_layout: u8,
    mm_w: u32,
    mm_h: u32,
    blt_us: u64,
    copy_us: u64,
    wc_pages: u64,
    scsi: Option<u8>,
    slot_exp: u8,
    st_log: &'d [(&'d str, u64, u16)],
    media: &'d mut shell::stfile::Media,
}

/// 라이브 창 하나(도움말·정보 …)의 그리기·키. `App::win_open` 으로 화면을 올리고 `App::win_step` 을 프레임마다 부른다 (한 프레임 단위로 풀린 창)
trait LiveView {
    /// 창을 그리고 바뀐 사각형 `(x, y, w, h)` 를 돌려준다
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32);
    /// 키 하나를 받고 닫아야 하면 true
    fn key(&mut self, k: overlay::Key) -> bool;
    /// 마우스 한 번 (화면 좌표, 왼쪽 단추를 누르고 있나): 다시 그려야 하면 true. 마우스를 안 쓰는 창은 기본(아무 일 없음)
    fn mouse(&mut self, _x: i32, _y: i32, _down: bool) -> bool {
        false
    }
    /// 바뀐 칸만 그리는 창인가 ([`Disp::paint_tiles`]) — MSX 화면 위에 뜨고 MSX 화소 위에 섞어 그리는 것(그림자)이 없는 창만 참
    fn tiles(&self) -> bool {
        false
    }
}

impl LiveView for shell::helpview::HelpView {
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32) {
        shell::helpview::HelpView::draw(self, c, &font::SMALL, sc)
    }
    fn key(&mut self, k: overlay::Key) -> bool {
        shell::helpview::HelpView::key(self, k)
    }
}

impl LiveView for shell::aboutwin::AboutView<'_> {
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32) {
        shell::aboutwin::AboutView::draw(self, c, &font::SMALL, sc)
    }
    fn key(&mut self, k: overlay::Key) -> bool {
        shell::aboutwin::AboutView::key(self, k)
    }
}

impl LiveView for shell::midifront::FrontWin<'_> {
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32) {
        shell::midifront::FrontWin::draw(self, c, &font::SMALL, sc)
    }
    fn key(&mut self, k: overlay::Key) -> bool {
        shell::midifront::FrontWin::key(self, k)
    }
    fn mouse(&mut self, x: i32, y: i32, down: bool) -> bool {
        shell::midifront::FrontWin::mouse(self, x, y, down)
    }
    fn tiles(&self) -> bool {
        true // 그림자 없이 창 칸 안만 칠함 — LCD·막대·단추가 바뀐 칸만 다시
    }
}

/// 키 하나(PC 키 표 번호)를 받아 `Ev` 로 답하는 라이브 창 (확인·고르기 창, 용량 부족 안내 창). `STAY` 면 아직 안 끝남
trait LiveRawView {
    type Ev: PartialEq;
    const STAY: Self::Ev;
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32);
    fn key(&mut self, code: u8) -> Self::Ev;
    /// 포인트가 있는 단추 (바뀌면 다시 그림)
    fn sel(&self) -> usize;
}

impl LiveRawView for shell::vhdform::Notice {
    type Ev = shell::vhdform::NoticeEv;
    const STAY: Self::Ev = shell::vhdform::NoticeEv::Stay;
    fn draw(&mut self, c: &mut overlay::Canvas<'_>, sc: u32) -> (u32, u32, u32, u32) {
        shell::vhdform::Notice::draw(self, c, &font::SMALL, sc)
    }
    fn key(&mut self, code: u8) -> Self::Ev {
        shell::vhdform::Notice::key(self, code)
    }
    fn sel(&self) -> usize {
        usize::from(self.sel)
    }
}

/// 입력 장치 창의 상태 (`App::input_open`·`App::input_step`)
/// 입력 장치 창의 조이스틱·마우스 그림(프로그램 안에 든 것)을 풀어 화면 크기 `size` 로 줄여 둔다.
/// 줄인 그림 자리는 한 번만 잡아 기종을 바꿔 다시 들어와도 그대로 쓰고, 풀 때 쓰는 큰 자리는 끝나면 돌려준다.
/// 자리가 없으면 빈 표(창이 간단한 그림으로 그림)
fn input_art_boot(t: &BspToken, size: (u32, u32)) -> (shell::inputwin::InArt, &'static [u8]) {
    use core::sync::atomic::AtomicUsize;
    use shell::inputwin::{InArt, JOY_PNG, MOUSE_PNG, add_joy, add_mouse};
    const STORE: usize = 3_000_000;
    const RGBA: usize = 1100 * 700 * 4 + 4096;
    static AT: AtomicUsize = AtomicUsize::new(0);
    let mut art = InArt::default();
    // 앞서 받은 조각을 쥔 앱은 이미 없어진 뒤다 (기종 바꾸기 = 앱을 새로 만듦)
    let Some(store) = hal::uefi::alloc_pages_keep(t, &AT, STORE) else {
        return (art, &[]);
    };
    let mut bufs = (
        hal::uefi::alloc_pages(t, RGBA, false),
        hal::uefi::alloc_pages(t, 300_000, false),
        hal::uefi::alloc_pages(t, RGBA, false),
    );
    if let (Some(tmp), Some(idat), Some(raw)) = (&mut bufs.0, &mut bufs.1, &mut bufs.2) {
        let mut cur = 0usize;
        if let Some((w, _, _)) = shell::pngdec::load_rgba_big(JOY_PNG, tmp, 2048, 1024, idat, raw) {
            add_joy(&mut art, tmp, w, size.0, size.1, store, &mut cur);
        }
        if let Some((w, _, _)) = shell::pngdec::load_rgba_big(MOUSE_PNG, tmp, 2048, 1024, idat, raw) {
            add_mouse(&mut art, tmp, w, size.0, size.1, store, &mut cur);
        }
    }
    for m in [bufs.0, bufs.1, bufs.2].into_iter().flatten() {
        let _ = hal::uefi::free_pages(t, m);
    }
    (art, store)
}

struct InputRun {
    win: shell::inputwin::InputWin,
    /// 화면 크기에 맞춰 줄여 둔 조이스틱·마우스 그림의 표 (그림 자리는 `App::in_store`)
    art: shell::inputwin::InArt,
    /// 마지막으로 그린 패드 연결 상태
    pad: [Option<&'static str>; 2],
    redraw: bool,
    done: bool,
}

/// 카메라 창의 상태 (`App::camera_open`·`App::camera_step`)
struct CamRun {
    win: shell::camwin::CamWin,
    /// 마지막으로 그린 상태와 마지막으로 얹은 장 번호
    live: shell::camwin::Live,
    seq: u32,
    redraw: bool,
    done: bool,
}

/// 믹서 창의 상태 (`App::mixer_open`·`App::mixer_step`)
struct MixRun {
    win: shell::mixwin::MixerWin,
    status: &'static str,
    redraw: bool,
    done: bool,
    /// 계기를 마지막으로 넣은 기계 프레임
    fed: u64,
}

/// 세부 믹서 창의 상태 (`App::linemix_open`·`App::linemix_step`)
struct LmRun {
    win: shell::linemix::LineMixWin,
    done: bool,
    /// 값을 마지막으로 넣은 때 (기계 프레임 / 2 — 30 번/초면 충분)
    fed: u64,
}

/// MIDI 믹서 창의 상태 (`App::midimix_open`·`App::midimix_step`; 창 본체 `MidiMixWin` 은 열고 닫아도 값을 기억하므로 `main_loop` 가 쥠)
struct MmRun {
    status: &'static str,
    redraw: bool,
    done: bool,
    /// 계기·채널 불을 마지막으로 갱신한 기계 프레임
    fed: u64,
    /// 값을 바꾼 뒤 아직 저장 안 함 — 닫을 때 자동 저장
    dirty: bool,
}

/// 기계 틀(`MidiBus`)이 없는 기종(MIDI 단자 없음)에서 MIDI 믹서 창이 그리는 빈 틀
static MM_EMPTY: EmptyBus = EmptyBus(core::cell::UnsafeCell::new(msx_core::mididev::MidiBus::new()));
/// 빈 기계 틀 (읽기만). 모두 0 인 값이라 쓰기 칸(`UnsafeCell`)에 두면 실행 파일에 실리지 않고(.bss) 불러올 때 0 으로 채워진다 — 읽기 전용 정적이면 58 KiB 가 파일에 들어감 (2026-12-12)
struct EmptyBus(core::cell::UnsafeCell<msx_core::mididev::MidiBus>);
// SAFETY: 아무도 쓰지 않는 값이라 여러 코어가 읽어도 됨 (`get` 은 공유 참조만 줌)
#[allow(unsafe_code)]
unsafe impl Sync for EmptyBus {}
impl EmptyBus {
    #[allow(unsafe_code)]
    fn get(&self) -> &msx_core::mididev::MidiBus {
        // SAFETY: 이 값에 `&mut` 를 주는 길이 없다
        unsafe { &*self.0.get() }
    }
}

/// 시스템 보기 창의 상태 (`App::sys_open`·`App::sys_step`). `buf` = 진단 글(`App::diag_text` 가 채운 부분)
struct SysRun<'b> {
    /// 진단 글 (시험판 Enter = 진단 저장이 씀)
    #[allow(dead_code)]
    buf: &'b [u8],
    /// 탭·고른 항목
    view: shell::sysview::SysView,
    /// 마지막으로 그린 초 (사용률 기록이 바뀔 때 다시 그림)
    fed: u64,
    redraw: bool,
    done: bool,
    /// 지난 1 초 때의 일꾼 누적 값 (사용률은 두 값의 차)
    snap: Option<rt_sched::stats::Snapshot>,
    /// 일꾼 코어별 사용률 % 기록 (오래된 것부터, 끝에서 채움)과 쓰는 일꾼 수·채운 칸
    wk: [[u8; shell::perf::HIST_N]; WK_MAX],
    wk_used: usize,
    wk_n: usize,
    /// 메모리 사용률 % 기록과 채운 칸, 마지막으로 읽은 (전체, 남음)
    mh: [u8; shell::perf::HIST_N],
    mh_n: usize,
    mem: Option<(u64, u64)>,
    /// 디스크(USB 파일 접근) 활성 시간 % 기록·채운 칸, 지난 1 초의 읽기·쓰기 횟수, 지난번 누적값, 최근 접근 기록
    ioh: [u8; shell::perf::HIST_N],
    ioh_n: usize,
    io_r: u32,
    io_w: u32,
    io_prev: Option<(u64, io_boot::iostat::Totals)>,
    io_rows: [shell::sysview::IoRow; io_boot::iostat::RING_N],
    io_rn: usize,
    /// CPU 온도(℃) — 1 초마다 읽음, 못 읽는 CPU 면 `None`
    temp: Option<i32>,
}

/// 창 안에서 다음 프레임을 기다리며 쉼: 다음 프레임 때까지, 길어야 0.5 ms (전의 펌웨어 `Stall` 은 코어가 계속 돌아 열이 났다). 못 재우는 CPU 는 전처럼 `Stall`
/// 돌려주는 값 = 쉰 시간(TSC). 부른 곳이 "쉼" 구간에 넣어야 창에 머문 시간이 바쁨으로 보이지 않는다
#[must_use]
fn win_rest(t: &BspToken, target: u64, tsc_hz: u64) -> u64 {
    let i0 = hal::time::tsc();
    let left = target.saturating_sub(i0).min(tsc_hz / 2_000);
    if !hal::cpu::nap(left as u32) {
        hal::uefi::stall(t, 500);
    }
    hal::time::tsc().saturating_sub(i0)
}

/// CPU 온도(℃): AMD Zen 은 SMN Tctl, Intel 은 코어 MSR (`hal::uefi` — 읽기만, 확인된 CPU 에서만). 설정 포트를 쓰므로 메인 코어에서만 부른다
fn cpu_temp_c() -> Option<i32> {
    hal::uefi::read_amd_tctl_mc()
        .map(|a| (a.tctl_mc + 500) / 1000)
        .or_else(hal::uefi::read_core_temp_c)
}

/// 시스템 보기가 기록하는 일꾼 코어 수 (실제 일꾼은 3 이하)
const WK_MAX: usize = 8;

/// USB 그림(키보드 도안 등)을 푸는 자리와 푼 결과 — 처음 쓸 때 한 번 잡고 계속 쓴다 (`App::load_pic`)
struct PicBufs {
    file: &'static mut [u8],
    idat: &'static mut [u8],
    raw: &'static mut [u8],
    scratch: &'static mut [u8],
    /// 키보드 도안(RGBA)과 크기. 없으면 `kb_wh` = (0, 0)
    kb: &'static mut [u8],
    kb_wh: (u32, u32),
    /// 읽어 본 그림 종류 (`kbdlay::LAYS` 번호, `usize::MAX` = 아직. 없어도 같은 종류는 다시 안 읽음)
    kb_lay: usize,
    /// 원본 RGBA 임시 자리
    tmp: &'static mut [u8],
    /// 시스템 보기 줄인 그림 모음과 그 표, 어느 (배율, 기종)로 읽었나
    sv_store: &'static mut [u8],
    sv_art: shell::sysdesk::Art,
    sv_key: (u32, u32),
    /// 시스템 보기를 열 때의 MSX 화면 작은 그림 (화소 4 바이트씩)
    thumb: &'static mut [u8],
    thumb_ok: bool,
    /// 작은 그림을 새로 딸 때마다 올리는 번호 (방 그림의 모니터 화면을 다시 겹칠지 가림)
    thumb_gen: u32,
    /// 구워 둔 방 그림(`Icons\Room3D\room.pan`): 처음 배치 탭을 열 때 자리를 잡고 조금씩 읽는다. 파일이 없거나 메모리가 모자라면 `None` 인 채(`room_tried`) 옛 그림으로
    room: Option<shell::room3d::Room<'static>>,
    room_tried: bool,
    /// 방 그림 읽기가 실패한 뒤 다음에 해 볼 때(TSC — USB 가 바쁠 때 0.5 초 사이를 두고 다시)·머리 읽기 실패 수·읽기 시작 때(TSC, 기록용)
    room_wait: u64,
    /// 방 그림 자리를 못 잡음: 돌려줄 수 없는 할당이라 다시 해 보지 않는다
    room_nomem: bool,
    room_miss: u32,
    room_t0: u64,
    /// 방 그림 읽기에서 가장 오래 걸린 한 걸음(TSC, 기록용)
    room_worst: u64,
    /// 옛 그림 위에 마지막으로 보인 읽기 알림(10 % 단위 + 1, 0 = 없음, 255 = 못 읽음)
    room_shown: u32,
    /// 펌웨어 메모리 지도 받는 자리 (시스템 보기 > 메모리)
    mm: &'static mut [u8],
    /// MIDI 전면창: 고른 탭 그림을 화면 크기로 늘려 둔 자리 (처음 열 때 잡음 — 배율이 더 커지면 다시)
    front: &'static mut [u32],
    /// MIDI 전면창 그림이 `tmp` 에 풀려 있으면 그 음원 종류들과 탭마다 자리 — 같은 구성으로 다시 열면 USB 에서 다시 읽지 않는다 (시스템 보기가 `tmp` 를 쓰면 지움)
    front_kinds: Option<[shell::midimix::DevSound; shell::midifront::MAX]>,
    front_pic: [Option<(usize, u32, u32)>; shell::midifront::MAX],
    /// `front` 에 다 늘려 둔 그림의 열쇠 (닫을 때 받아 둠 — 다시 열면 늘리지 않음). 그림을 다시 풀거나 자리를 새로 잡으면 지움
    front_done: Option<shell::midifront::ScaleKey>,
}

/// 모니터 안에 비출 MSX 화면 작은 그림 크기
const SV_TW: u32 = 256;
const SV_TH: u32 = 192;

/// 기종 이름 해시 (그림을 다시 읽을지 가림)
fn machine_hash(s: &str) -> u32 {
    s.bytes().fold(2_166_136_261u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(16_777_619)
    })
}

/// MIDI 전면창의 파일 연주 한 곡 (마스터님 2026-12-12): 고른 기기 한 대로만 보낸다. 곡 바이트는 `MidiUi::play_buf` 앞 `len` 바이트
/// (연주 목록에서 복사 — 고르기 창이 목록을 고치거나 빌려 가도 지금 곡은 그대로)
struct FilePlay {
    /// 기계 틀 칸
    dev: usize,
    smf: msx_core::smf::SmfPlay,
    len: usize,
    /// 연주 목록의 몇 번째 곡 — 끝나면 다음 곡. `None` = 목록에서 빠진 곡 (끝나면 멈춤)
    idx: Option<usize>,
    /// 파일 이름 (경로 빼고)
    name: [u8; 64],
    name_len: usize,
    /// 시작한 TSC — 이 뒤에 MSX 프로그램이 MIDI 를 보내면 곡을 멈추고 MSX MIDI 를 연주
    t0: u64,
    /// 음원 리셋([`msx_core::smf::song_reset`])을 마치기를 기다리는 남은 프레임 (그동안 곡은 안 감)
    wait: u8,
}

/// 곡을 시작하기 전 음원 리셋을 기다리는 프레임 수 (60 분의 1 초)
const FILE_RESET_FRAMES: u8 = 30;

/// 연주 목록 자리·지금 곡 자리 크기 (한 번 잡아 계속 씀 — 목록의 곡을 모두 합쳐 이만큼)
const MIDI_FILE_MAX: usize = 6 << 20;

/// 전면창에서 음원을 잠깐 바꿔 쓰기 전의 MSX 쪽 MIDI 설정 (창을 닫거나 MSX 가 MIDI 를 내면 이것으로 되돌림 — 설정 파일에는 늘 이쪽이 나감)
struct FrontOrig {
    dev: [msx_core::mididev::MidiDev; msx_core::mididev::MIDI_DEV_MAX],
    n: usize,
    /// GS 기종 번호 · 틀 없는 음원 방식 · 설정의 `MidiSynth` · 설정의 MIDI 줄(기종별 기록 포함)
    set: Option<u8>,
    synth: u8,
    cur_synth: Option<u8>,
    cfg: shell::midicfg::MidiCfg,
    /// 바꾼 때 (이 뒤에 MSX 가 MIDI 를 내면 되돌림)
    at: u64,
    /// 바꿔 끼운 자리 비트 (빼서 자리가 밀렸으면 모두) — 그 밖의 자리에서 바꾼 음량·좌우는 되돌릴 때 살린다
    touched: u8,
}

/// CM-32P 보드와 풀어 둔 웨이브 공간 (CM-64 의 PCM 쪽)
type CarryCm = (&'static mut msx_core::cm32p::board::Cm32p, &'static [u8]);

/// 기종을 바꿔도 이어 쓰는 MIDI 음원들 — MIDI 기기는 MSX 와 따로 있는 기계 (마스터님 2026-12-12): 기종을 바꿔도 롬을 다시 읽지 않고 음원 상태도 그대로.
/// 음원 메모리는 프로그램이 끝날 때까지 안 돌려주므로(`alloc_pages`) 다음 세션에서 그대로 쓴다. 음원마다 그것을 만든 고르기의 지문을 같이 둔다
#[derive(Default)]
struct MidiCarry {
    /// GM 음원(FM·SoundFont)과 읽어 넣은 SoundFont 이름 지문 (GM 칸 · GS 칸)
    gm: Option<(&'static mut msx_core::gmsynth::Gm5, u32, u32)>,
    /// MT-32/CM-32L 과 롬 파일 지문, 붙은 CM-32P (CM-64)
    mt32: Option<(&'static mut msx_core::mt32::Synth, u32, Option<CarryCm>)>,
    /// GS 롬 음원 (SC-55 … SC-8850) 과 그 묶음 번호 (`Sc55Set`)
    sc55: Option<(&'static mut dyn msx_core::gs::GsSynth, u8)>,
}

impl MidiCarry {
    /// MT-32 롬 고르기 지문 (제어 롬 · PCM 롬 이름)
    fn mt_key(r: (&str, &str)) -> u32 {
        machine_hash(r.0) ^ machine_hash(r.1).rotate_left(1)
    }

    /// 새 세션의 고르기에 맞춘다: 맞는 음원은 남기고 그 읽기(`want` 의 번호)를 지운다 — 2 GM SoundFont · 3 MT-32 · 4 GS 롬 · 5 GS SoundFont · 6 CM-32P.
    /// 고르기가 다르거나 이번에 안 쓰는 음원은 돌려준다(다음 기종 바꾸기 때 다시 넘김)
    fn fit(&mut self, want: &mut [u8; 5], mt: u32, set: u8, sf: u32, gs: u32) -> MidiCarry {
        let wants = |c: u8| want.contains(&c);
        let mut spare = MidiCarry::default();
        if self.mt32.as_ref().is_some_and(|m| m.1 != mt || !wants(3)) {
            spare.mt32 = self.mt32.take();
        }
        if self.sc55.as_ref().is_some_and(|s| s.1 != set || !wants(4)) {
            spare.sc55 = self.sc55.take();
        }
        for c in want.iter_mut() {
            let have = match *c {
                3 => self.mt32.is_some(),
                6 => self.mt32.as_ref().is_some_and(|m| m.2.is_some()), // CM-32P 는 붙어서 넘어온 것이 있을 때만 (CM 없는 MT-32 를 받았으면 읽어야 함)
                4 => self.sc55.is_some(),
                2 => self.gm.as_ref().is_some_and(|g| g.1 == sf),
                5 => self.gm.as_ref().is_some_and(|g| g.2 == gs),
                _ => false,
            };
            if have {
                *c = 0;
            }
        }
        spare
    }
}

/// 키 편집기 창의 상태 (`App::keyed_open`·`App::keyed_step`)
struct KeyedRun {
    status: &'static str,
    /// 고른 키 (`kbdlay::LAYS[lay].keys` 번호)
    sel: usize,
    /// 이 기종의 그림 종류 (`kbdlay::LAYS` 번호, 9.0.23 `km_machine_lay`)
    mach_lay: usize,
    /// 기본 그림을 보는 중 (Tab·칩으로 기본 그림 ↔ 기종 그림, 기종마다 설정 `KeyViewDef` 에 기억)
    def_view: bool,
    /// 마지막으로 그린 화면의 누를 자리
    geo: shell::keyed::Geo,
    /// Enter 로 고른 MSX 키에 쓸 PC 키를 기다리는 중
    capture: bool,
    /// 이미 다른 MSX 키로 정한 PC 키를 바꿀지 묻는 중: (PC 키, 지금 MSX 키)
    ask: Option<(u8, u8)>,
    /// 바꾼 것이 있음 (닫을 때 저장)
    dirty: bool,
    redraw: bool,
    done: bool,
}

/// 단축키 편집기 창의 상태 (`App::sced_step`)
struct ScRun {
    win: shell::scwin::ScWin,
    redraw: bool,
    done: bool,
}

/// MIDI 기계 틀(`MidiBus`)을 돌려준다: MIDI 단자가 있어 기계에 끼워졌으면 `m.dev.ext.synth.midibus`, 아직 단자가 없으면 `midi.placed` — 있는 쪽.
/// 매크로인 까닭: 필드 경로로 풀려야 부르는 쪽이 `cur`·`midi.synth` 등 다른 필드를 함께 빌릴 수 있음.
macro_rules! midi_bus_of {
    ($a:expr) => {
        match $a.m.dev.ext.synth.midibus.as_deref_mut() {
            Some(b) => Some(b),
            None => $a.midi.placed.as_mut().map(|(b, _)| &mut **b),
        }
    };
}
/// MIDI 기계 틀을 기계에 끼우는 몸통을 필드 경로로 푼 매크로 (`App::midi_attach`, 그리고 상태를 불러오는 닫힘 안에서 `link.fwv` 를 빌린 채 쓰려고 — 메서드면 `app` 전체를 빌려 막힘)
macro_rules! midi_attach_of {
    ($a:expr) => {{
        if ($a.m.dev.io.midi.on || $a.m.dev.sfg_midi().is_some() || $a.m.dev.mm_midi().is_some() || $a.midi.front_port)
            && $a.m.dev.ext.synth.midibus.is_none()
            && let Some((bus, mrec)) = $a.midi.placed.take()
        {
            msx::enable_midibus(&mut $a.m, Some(bus));
            $a.audio.midi_out.rec = Some(mrec);
        }
    }};
}
/// 지금 고른 SoundFont 파일 이름 (`MidiUi` 의 `sf_buf`·`sf_len` 을 필드로 읽어 다른 필드를 같이 빌릴 수 있게 매크로)
macro_rules! sf_name_of {
    ($u:expr) => {
        core::str::from_utf8(&$u.sf_buf[..$u.sf_len]).unwrap_or("")
    };
}
/// 지금 고른 SoundFont 파일 이름 (부팅 앞쪽의 지역 `sf_buf`·`sf_len` 을 읽음 — 옛 지역 매크로 `sf_name!`)
fn sf_name_str(buf: &[u8], len: usize) -> &str {
    core::str::from_utf8(&buf[..len]).unwrap_or("")
}
/// 롬 · 음원 풀다운이 폴더·롬 파일을 볼 길 (넘겨받은 USB, 없으면 펌웨어 볼륨): `with_rom_io!(fwv, t, tsc_hz, usbio, scratch, |io| 쓰기)` — 볼륨이 없으면 `None`
macro_rules! with_rom_io {
    ($fwv:expr, $t:expr, $tsc_hz:expr, $usbio:expr, $scratch:expr, |$io:ident| $body:expr) => {{
        if $scratch.is_none() {
            *$scratch = hal::uefi::alloc_pages($t, io_boot::CH, false);
        }
        let st: Option<&mut dyn usbmenu::Vol> = match $usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => $fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
        };
        match (st, $scratch.as_deref_mut()) {
            (Some(st), Some(scr)) => {
                let mut $io = usbmenu::VolRoms::new(st, $tsc_hz, scr);
                Some($body)
            }
            _ => None,
        }
    }};
}

/// `App::new` 에 넘기는 재료 — 구조조정 P4 5-A 남은 덩이 4: 부팅 앞쪽이 지역 값으로 만들어 둔 것 중 `App` 의 묶음(`pace`·`disp`·`cs`·`misc`·`menu`·`reset`·`midi`·`perf`·`prof`)을
/// 짜는 데 드는 값만 모은 것. 값은 읽기·옮기기만 하고 계산은 `App::new` 가 옛 자리와 같은 순서로 한다.
struct AppNew<'a> {
    tsc_hz: u64,
    /// 프레임 고리 시작 때의 TSC
    t_start: u64,
    m: msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    audio: shell::audio::Audio,
    link: IoLink,
    hid: Ui,
    prn: Prn,
    sd: Sound<'a>,
    cur: Settings,
    net_icon: Option<io_boot::NetProxy>,
    sram_ctl: Option<cartio::SramCtl>,
    /// 읽은 설정 (`Reset` 의 기본값을 정함)
    ini: Settings,
    // 화면 묶음 재료
    vsync: Option<VsyncNow>,
    scr: Screen,
    mn: hal::uefi::gop::ModeNow,
    gop: Gop,
    back: &'static mut [u32],
    direct: bool,
    icons: shell::status::Status,
    // 카트리지 묶음 재료
    pick_name: [u8; io_svc::PATH_MAX],
    pick_name_b: [u8; io_svc::PATH_MAX],
    specials: shell::cartctl::Specials<'a>,
    tape_name: ([u8; io_svc::PATH_MAX], usize),
    boot_sp: [i16; msx::CART_SLOTS],
    sram_rom: [([u8; io_svc::PATH_MAX], usize); msx::CART_SLOTS],
    sram_special: [bool; msx::CART_SLOTS],
    // MIDI 묶음 재료
    midi_synth: u8,
    midi_assets: shell::midiload::MidiLoad,
    placed: Option<(
        &'static mut msx_core::mididev::MidiBus,
        &'static mut msx_core::mididev::MidiRec,
    )>,
    sf_buf: [u8; settings::NAME_MAX],
    sf_len: usize,
    /// 지난 기종에서 넘겨받았지만 이번에 안 쓴 MIDI 음원
    midi_spare: MidiCarry,
}

impl<'a> App<'a> {
    /// 부팅 앞쪽이 만든 값으로 앱(기계와 프레임 고리 묶음)을 짠다 — 옛 `main_loop` 의 `let mut app = App { … }` 앞뒤 묶음 만들기를 그대로 옮긴 것(순서 그대로).
    fn new(p: AppNew<'a>) -> Self {
        let AppNew {
            tsc_hz,
            t_start,
            m,
            audio,
            link,
            hid,
            prn,
            sd,
            cur,
            net_icon,
            sram_ctl,
            ini,
            vsync,
            scr,
            mn,
            gop,
            back,
            direct,
            icons,
            pick_name,
            pick_name_b,
            specials,
            tape_name,
            boot_sp,
            sram_rom,
            sram_special,
            midi_synth,
            midi_assets,
            placed,
            sf_buf,
            sf_len,
            midi_spare,
        } = p;
        let pace = Pace::new(tsc_hz * FRAME_T / Z80_HZ, tsc_hz, t_start);
        let perf = Perf::new(tsc_hz, t_start);
        // 프레임 프로파일러 (P0, 시험판 전용 — 제품판은 크기 0 의 빈 함수): 구간별 TSC 합, 1 초마다 요약 → 부팅 기록·DIAG.TXT·(PROF.TXT 가 있으면) 화면 위 띠
        let prof = Prof::new(tsc_hz, t_start);
        // 묶음: `joy_paused` = 일시 정지 (9.0.23 `A_RUN_PAUSE`, 패드 Select·Pause 키·메뉴 — 기계를 안 돌리고 소리는 끊는다), `rec_full` = 녹음·녹화 버퍼가 가득 참 (메인 고리가 저장하고 끝냄), `sram_ctl` = 카트리지 SRAM 저장 제어
        let misc = Misc {
            mode: Mode::Run,
            rec_full: (false, false),
            sram_ctl,
            midi_was_muted: false,
            cam_until: 0,
            cam_shown: 0,
            rec_wav_f: None,
            rec_vid_f: None,
        };
        let disp = Disp {
            vsync,
            scr,
            mn,
            gop,
            back,
            direct,
            icons,
            live_dirty: None,
            vid_seq: None,
            vid_view: 0,
            vid_hint: false,
            full_shown: false,
            full_hold: 0,
            full_over: false,
            live_redraw: false,
            pop_last: None,
            pop_tile: None,
            pop_save: &mut [],
            pop_toast: None,
            ptr_shown: None,
            skipped: false,
            wn_shown: false,
            tape_shown: false,
            toast: Toast::new(tsc_hz),
            behind: None,
            behind_buf: None,
            help_save: &mut [],
        }; // 화면 묶음 (이 아래에서는 `disp.scr` 등으로 씀)
        // 메뉴 막대 기억 (9.0.23 `mem_bar`·`recall_*` — F10 으로 다시 열면 직전 메뉴, 대조 점검 40번), 다음 프레임에 그대로 다시 열 메뉴
        // (9.0.23 menu_key 의 keep 동작·창에서 Esc = `dialog_back` 의 snap — 대조 점검 38·39번), 메뉴에서 연 창의 메뉴 (Esc 로 돌아갈 곳)
        // LAlt+↑+↓ 같이 = 무음: 음량 키 앞의 음량·무음 (9.0.23 `vol_undo`·`muted_undo`, 대조 점검 36번)
        let menu = MenuUi {
            mem: shell::menubar::MenuBar::new(),
            back: None,
            wired_card: false,
            snap: None,
            ptr_x: disp.mn.w as i32 / 2,
            ptr_y: disp.mn.h as i32 / 2,
            ptr_btn: 0,
            wptr: false,
            pad_start: false,
            vol_undo: 70,
            muted_undo: false,
            slot_back: None,
            props_back: false,
            props_hold: None,
            slot_base: [0; msx::CART_SLOTS],
            slot_menu: None,
            disk_back: None,
            disk_next: None,
            disk_menu: None,
            hard_back: None,
            hard_menu: None,
            hard_sig0: None,
            tape_back: None,
            front_back: false,
            tape_menu: None,
            hard_dos: [(0, 0); 2],
            quiet_eject: false,
            hot: None,
            ret: None,
            ret_snap: None,
            corner: (0, false),
        }; // 묶음: PC 포인터(메뉴·창 위)·메뉴 기억·되돌릴 음량
        let rec = recctl::Rec::new();
        let cs = Cart {
            pick_name,
            pick_name_b,
            specials,
            tape_name,
            boot_sp,
            sram_rom,
            sram_special,
            sp_avail: [0i8; 128],
            sp_probe: extdev::SpProbe::default(),
        }; // 특수 카트리지 종류마다 롬 파일 있음(1)·없음(−1)·아직 안 잼(0) — 9.0.23 `sp_avail` (한 번 재고 기억)
        // "삽입 후 리셋" (9.0.23 `ResetAfterInsert` 기본 켬·`DiskResetAfterInsert` 기본 끔 — 설정 파일 값이 있으면 그것)
        let reset = Reset {
            after_cart: ini.reset_after_insert != Some(false),
            after_disk: ini.disk_reset_after_insert == Some(true),
            hd_ins: ini.hd_reset_insert != Some(false), // 9.0.23 `HdResetInsert`(기본 켜짐): 하드 디스크 삽입 뒤 다시 시작
            hd_eject: ini.hd_reset_eject == Some(true), // 9.0.23 `HdResetEject`(기본 꺼짐): 하드 디스크를 꺼낸 뒤 다시 시작
            vhd_ins: ini.vhd_reset_insert != Some(false), // 9.0.23 `VhdResetInsert`(기본 켜짐): 가상 하드 연결·연결 끊기 뒤 다시 시작 (실행 중 연결 창이 생기면 그 길이 씀)
        };
        App {
            m,
            rec,
            pace,
            disp,
            audio,
            link,
            hid,
            prn,
            reset,
            cs,
            sd,
            misc,
            menu,
            want: Want::default(),
            cur,
            net_icon,
            ov: shell::ovbar::Ov::new(),
            ovd: shell::ovbar::Drawn::new(),
            ov_btn: 0,
            ov_act: None,
            pics: None,
            in_art: shell::inputwin::InArt { joy: None, mouse: None },
            in_store: &[],
            in_key: (0, 0),
            ov_card: [(Act::None, Act::None); 14],
            stsave: None,
            shot: None,
            st_queued: None,
            st_load: None,
            romjob: romio::Job::default(),
            copy_area: None,
            grow_mem: None,
            grow_reboot: false,
            vdp_boot: 0, // `main_loop` 이 부팅 설정 값으로 채움
            gamedb: None,
            gamedb_dirty: false,
            rom_done: None,
            hd_act: (0, 0),
            midi: MidiUi {
                synth: midi_synth,
                assets: midi_assets,
                test: None,
                placed,
                mt_scan: None,
                mt_scan_buf: None,
                pick_dim: None,
                rom_memo: None,
                front_orig: None,
                front_port: false,
                gs_cache: [const { None }; 17],
                cm_spare: None,
                sf_buf,
                sf_len,
                prog_t0: 0,
                prog_on: false,
                prog_last: ("", 0),
                held_frames: 0,
                spare: midi_spare,
                play: None,
                list: None,
                play_buf: None,
                hold: false,
                reopen: false,
                front_sel: 0,
                front_cc: [msx_core::jv1080::synth::CC_CENTER; 2],
                last_play: None,
                front_keep: None,
            },
            perf,
            prof,
            wifi_auto: shell::wifiwin::WifiAuto::new(),
            wifi_bg: None,
            wifi_hold: false,
        }
    }
}

impl App<'_> {
    /// 볼륨을 쓰는 도구 창(파일 관리자·이미지 만들기·USB 안전 제거·USB 전체 용량·인쇄 보기·기종 편집기)의 한 프레임: 다시 그릴 일이 있으면 그리고,
    /// PC 키 하나를 날것으로 받아 창에 넘긴다(USB 를 기다리는 동안에도 넘겨받은 USB 면 기계가 돈다 — [`App::tool_job`]). `lens` = 드라이브 A·B 이미지 경로 길이. 닫아야 하면 true
    #[allow(clippy::too_many_arguments)]
    fn tool_step_vol(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        l: &mut LiveLoc<'_, '_>,
        scratch: &mut [u8],
        lens: (usize, usize),
        mk: &mut MenuKeys,
        sc: u32,
        win: &mut dyn shell::toolwin::ToolWin,
        redraw: &mut bool,
    ) -> bool {
        let (len_a, len_b) = lens;
        let usbio = &mut *l.usbio;
        if *redraw || core::mem::take(&mut self.disp.live_redraw) {
            *redraw = false;
            let ptr = self.ptr_draw(sc);
            self.disp.paint(t, ptr, |cv| {
                with_tool_host(
                    vol_of(usbio, &mut self.link.fwv),
                    tsc_hz,
                    &mut scratch[..],
                    media_in_use(&self.link.hard, &self.link.disk_sync, len_a, len_b),
                    &mut self.link.usb_ejected,
                    |hh| win.draw(cv, &font::SMALL, sc, &*hh),
                )
            });
        }
        let mut done = false;
        // 창이 맡긴 파일 복사 중에는 키·마우스를 읽지 않는다 ([`App::tool_copy`])
        if win.pending_copy().is_some() {
            return false;
        }
        if !win.has_mouse() && self.win_rclick() {
            mk.esc = true; // 마우스를 받지 않는 도구 창: 오른쪽 단추 = 닫기 (Esc)
        }
        if let Some(code) = mk.poll_raw(t, usbio.as_mut()) {
            *redraw = true;
            let fl = self.tool_job(&mut l.env, usbio, &mut scratch[..], lens, |hh| {
                win.key(code, hh)
            });
            done = fl == shell::toolwin::Flow::Close;
        }
        // 마우스 (마우스가 있는 창만 — 지금은 파일 관리자, 9.0.23 `hc_dc`): 키와 같은 길
        if !done
            && win.has_mouse()
            && let Some(p) = self.win_ptr()
        {
            *redraw = true;
            let fl = if p.press != 0 || p.wheel != 0 {
                self.tool_job(&mut l.env, usbio, &mut scratch[..], lens, |hh| {
                    win.mouse(&p, hh)
                })
            } else {
                // 가리키기만 하면 USB 를 건드리지 않으므로 기계를 멈추지 않음
                with_tool_host(
                    vol_of(usbio, &mut self.link.fwv),
                    tsc_hz,
                    &mut scratch[..],
                    media_in_use(&self.link.hard, &self.link.disk_sync, len_a, len_b),
                    &mut self.link.usb_ejected,
                    |hh| win.mouse(&p, hh),
                )
            };
            done = fl == shell::toolwin::Flow::Close;
        }
        done
    }
    /// USB 늘리기 실행 (9.0.23 `grow_start`): 부팅 USB 디스크 전체를 펌웨어 BlockIo 로 읽고 쓰며 진행을 창에 그린다.
    /// 메인 코어에서 막고 도는 사용자 확인 뒤 일회성 정비 작업 — 그동안 MSX·소리는 멈춘다(USB 쓰기와 같은 `blocking`).
    /// 끝나면(`Done`) 펌웨어 FAT 가 옛 내용을 덮지 않도록 이후 USB 쓰기를 모두 막는다.
    fn grow_run(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        sc: u32,
        win: &mut dyn shell::toolwin::ToolWin,
        name: &str,
    ) {
        use shell::toolwin::{GrowEnd, GrowEv};
        struct Obs<'a> {
            win: &'a mut dyn shell::toolwin::ToolWin,
            disp: &'a mut Disp,
            t: &'a BspToken,
            ptr: Option<(u32, u32, u32)>,
            sc: u32,
            gap: u64,
            last: u64,
            stage: &'static str,
            tsc_hz: u64,
        }
        impl Obs<'_> {
            fn repaint(&mut self, force: bool) {
                let now = hal::time::tsc();
                if !force && now.wrapping_sub(self.last) < self.gap {
                    return;
                }
                self.last = now;
                self.win.tick((now / (self.tsc_hz / 1000).max(1)) as u32); // 접시·팔이 움직이는 시계
                let (win, sc) = (&mut *self.win, self.sc);
                self.disp.paint(self.t, self.ptr, |cv| {
                    win.draw(cv, &font::SMALL, sc, &toolhost::NoVol)
                });
            }
        }
        impl fs::grow::GrowObserver for Obs<'_> {
            fn progress(&mut self, pct: u8, what: &'static str) {
                let changed = what != self.stage;
                self.stage = what;
                self.win.grow_event(GrowEv::Progress(pct, what));
                self.repaint(changed);
            }
            fn detail(&mut self, done: u32, total: u32, path: &str) {
                self.win.grow_event(GrowEv::Detail(done, total, path));
                self.repaint(false);
            }
        }
        // 복사하기 전에 바뀐 SRAM·플래시를 USB 에 (설정은 창을 열 때 저장함). 못 쓰면 시작하지 않는다 — 새 파티션에 옛 내용이 남고 이후 쓰기는 막히므로
        if let (Some(ctl), Some(fv)) = (self.misc.sram_ctl.as_mut(), self.link.fwv.as_deref_mut()) {
            let failed = ctl.sram.failed;
            blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                ctl.save_all(
                    &mut self.m,
                    tsc_hz,
                    &sram_src(&self.cs.sram_rom, &self.cs.sram_special, name),
                    fv,
                )
            });
            if ctl.sram.failed > failed {
                bootlog::rec_now(format_args!("usb grow result: could not save SRAM first"));
                win.grow_event(GrowEv::End(GrowEnd::Failed("could not save SRAM first")));
                return;
            }
        }
        let ptr = self.ptr_draw(sc);
        let Some(mem) = self.grow_mem.as_deref_mut() else {
            bootlog::rec_now(format_args!("usb grow result: not enough memory"));
            win.grow_event(GrowEv::End(GrowEnd::Failed("not enough memory")));
            return;
        };
        // 진단: Enter 를 눌러 시작하는 순간의 로그를 먼저 파일로
        let res = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
            let mut obs = Obs {
                win: &mut *win,
                disp: &mut self.disp,
                t,
                ptr,
                sc,
                gap: tsc_hz / 16,
                last: 0,
                stage: "",
                tsc_hz,
            };
            growio::run(t, mem, &mut obs)
        });
        let end = match res {
            fs::grow::GrowResult::Done => {
                hal::uefi::sfs::lock_writes();
                GrowEnd::Done
            }
            fs::grow::GrowResult::AlreadyFull => GrowEnd::Already,
            fs::grow::GrowResult::Unsure(why) => {
                hal::uefi::sfs::lock_writes();
                GrowEnd::Unsure(why)
            }
            fs::grow::GrowResult::Failed(why) => GrowEnd::Failed(why),
        };
        // 진단: 결과를 다음 부팅까지 남김 (늘리기 부팅은 로그 파일이 안 남을 수 있음 — 2026-12-22 "리턴을 누르면 오류 나")
        bootlog::rec_now(format_args!("usb grow result: {end:?}"));
        win.grow_event(GrowEv::End(end));
    }
    /// 볼륨이 필요 없는 도구 창(유선·무선 네트워크 창)의 한 프레임: 시계(`tick`)를 먹이고, 다시 그릴 일이 있으면 그리고, PC 키 하나를 날것으로 받아 창에 넘긴다.
    /// 닫아야 하면 true (부르는 쪽이 이어서 `live_wait`). `now_ms` = 부팅 뒤 지난 ms
    #[allow(clippy::too_many_arguments)]
    fn tool_step_nv(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        usb: Option<&mut io_boot::Storage>,
        win: &mut dyn shell::toolwin::ToolWin,
        sc: u32,
        redraw: &mut bool,
        now_ms: u32,
    ) -> bool {
        let mut nv = toolhost::NoVol;
        *redraw |= win.tick(now_ms);
        if *redraw || core::mem::take(&mut self.disp.live_redraw) {
            *redraw = false;
            let ptr = self.ptr_draw(sc);
            self.disp
                .paint(t, ptr, |cv| win.draw(cv, &font::SMALL, sc, &nv));
        }
        let mut done = false;
        if self.win_rclick() {
            mk.esc = true; // 오른쪽 단추 = 닫기 (Esc)
        }
        if let Some(code) = mk.poll_raw(t, usb) {
            *redraw = true;
            win.mods(mk.hot_mods());
            done = win.key(code, &mut nv) == shell::toolwin::Flow::Close;
        }
        done
    }
    /// 시스템 보기 배치 탭 그림(`Icons\Sysview\*.png`·`Icons\Machines\<기종>.png`)을 USB 에서 읽어 장면 배율 `k` 로 줄여 둔다 (9.0.23 `sv_sprites_load`·`sv_load_img`).
    /// 같은 기종·배율이면 다시 안 읽는다. 하나라도 크기가 안 맞으면 그 그림만 빠지고(`Art::ok` 가 아니면 간단한 내장 그림)
    fn load_sv_art(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usb: Option<&mut io_boot::Storage>,
        machine: &str,
        k: u32,
    ) {
        use shell::sysdesk::{Art, SP_N, SPR_FILES, Sp, Spr, txt_get};
        if self.pics.is_none() {
            let Some(pb) = Self::alloc_pics(t) else {
                return;
            };
            self.pics = Some(pb);
        }
        let Some(pb) = self.pics.as_mut() else { return };
        if pb.sv_key == (k, machine_hash(machine)) {
            return;
        }
        pb.sv_key = (k, machine_hash(machine));
        pb.sv_art = Art::new();
        (pb.front_kinds, pb.front_done) = (None, None); // 아래가 `tmp` 에 다른 그림을 푼다 — MIDI 전면창 그림은 다음에 다시 읽고 다시 늘림
        let vol: Option<&mut dyn usbmenu::Vol> = match usb {
            Some(st) => Some(st as &mut dyn usbmenu::Vol),
            None => self
                .link
                .fwv
                .as_deref_mut()
                .map(|f| f as &mut dyn usbmenu::Vol),
        };
        let mut vol = vol;
        let mut cur = 0usize;
        // 파일 하나를 읽어 풀고 폭 `dw` 로 줄여 store 에 넣는다 → (Spr, 원본 폭, 원본 높이). USB 에 없으면 프로그램 안의 기본 그림
        let one = |vol: &mut Option<&mut dyn usbmenu::Vol>,
                   pb: &mut PicBufs,
                   base: &str,
                   dw: u32,
                   cur: &mut usize|
         -> Option<(Spr, u32, u32)> {
            let mut path = [0u8; 80];
            let mut n = 0;
            for part in [base, ".png"] {
                path[n..n + part.len()].copy_from_slice(part.as_bytes());
                n += part.len();
            }
            let p = core::str::from_utf8(&path[..n]).ok()?;
            let len = vol
                .as_deref_mut()
                .and_then(|v| usbmenu::read_path(v, tsc_hz, pb.scratch, p, pb.file));
            let png: &[u8] = match len {
                Some(l) => &pb.file[..l],
                None => shell::sysdesk::embedded(p)?,
            };
            let (w, h, _) = shell::pngdec::load_rgba_big(png, pb.tmp, 2048, 1024, pb.idat, pb.raw)?;
            let dh = (h * dw / w).max(1);
            let bytes = (dw * dh * 4) as usize;
            if *cur + bytes > pb.sv_store.len() {
                return None;
            }
            shell::sysdesk::scale_rgba(
                &pb.tmp[..(w * h * 4) as usize],
                w,
                h,
                &mut pb.sv_store[*cur..*cur + bytes],
                dw,
                dh,
            );
            let mut spr = Spr {
                off: *cur,
                w: dw,
                h: dh,
                ..Spr::default()
            };
            *cur += bytes;
            // 같은 이름 .png.txt (body·screen·label 자리를 같은 비율로)
            let mut tp = [0u8; 84];
            let tn = {
                tp[..n].copy_from_slice(&path[..n]);
                tp[n..n + 4].copy_from_slice(b".txt");
                n + 4
            };
            let tpath = core::str::from_utf8(&tp[..tn]).unwrap_or("");
            let tl = vol
                .as_deref_mut()
                .and_then(|v| usbmenu::read_path(v, tsc_hz, pb.scratch, tpath, pb.file));
            let ttxt: Option<&[u8]> = match tl {
                Some(l) => Some(&pb.file[..l]),
                None => shell::sysdesk::embedded(tpath),
            };
            if let Some(tb) = ttxt {
                let text = core::str::from_utf8(tb).unwrap_or("");
                let sc = |v: i32| (i64::from(v) * i64::from(dw) / i64::from(w)) as i32;
                for (j, key) in ["slot0", "slot1", "slot2", "slot3"].into_iter().enumerate() {
                    if let Some(v) = txt_get(text, key) {
                        spr.slot[j] = [sc(v[0]), sc(v[1]), sc(v[2])];
                    }
                }
                if let Some(v) = txt_get(text, "body") {
                    (spr.bx, spr.by, spr.bw, spr.bh) = (sc(v[0]), sc(v[1]), sc(v[2]), sc(v[3]));
                } else {
                    (spr.bx, spr.by, spr.bw, spr.bh) = (0, 0, dw as i32, dh as i32);
                }
                if let Some(v) = txt_get(text, "screen") {
                    (spr.sx, spr.sy, spr.sw, spr.sh) = (sc(v[0]), sc(v[1]), sc(v[2]), sc(v[3]));
                }
                if let Some(v) = txt_get(text, "label") {
                    (spr.lx, spr.ly, spr.lw, spr.lh) = (sc(v[0]), sc(v[1]), sc(v[2]), sc(v[3]));
                }
            } else {
                (spr.bx, spr.by, spr.bw, spr.bh) = (0, 0, dw as i32, dh as i32);
            }
            Some((spr, w, h))
        };
        let mut art = Art::new();
        for i in 0..SP_N {
            let (name, wd) = SPR_FILES[i];
            let mut base = [0u8; 40];
            let pre = "Icons/Sysview/";
            base[..pre.len()].copy_from_slice(pre.as_bytes());
            base[pre.len()..pre.len() + name.len()].copy_from_slice(name.as_bytes());
            let b = core::str::from_utf8(&base[..pre.len() + name.len()]).unwrap_or("");
            // 확장 박스 칸 0~3 의 카트리지는 칸마다 폭이 다르다 (expander.png.txt 의 slotN 폭, 이미 줄인 값)
            let wd_px = if i >= Sp::Cx0 as usize {
                let sw = art.spr[Sp::Exp as usize].map_or(0, |e| e.slot[i - Sp::Cx0 as usize][2]);
                if sw <= 8 {
                    continue;
                }
                sw as u32
            } else {
                (wd * k / 1024).max(8)
            };
            art.spr[i] = one(&mut vol, pb, b, wd_px, &mut cur).map(|x| x.0);
        }
        // 본체 사진: 기종 이름.png → default.png (시안 폭 560)
        let dw = (560 * k / 1024).max(8);
        let mut mb = [0u8; 64];
        let mpre = "Icons/Machines/";
        mb[..mpre.len()].copy_from_slice(mpre.as_bytes());
        let mn = machine.len().min(40);
        mb[mpre.len()..mpre.len() + mn].copy_from_slice(&machine.as_bytes()[..mn]);
        let mname =
            core::str::from_utf8(&mb[..mpre.len() + mn]).unwrap_or("Icons/Machines/default");
        let body = one(&mut vol, pb, mname, dw, &mut cur)
            .map(|x| (x, mname))
            .or_else(|| {
                one(&mut vol, pb, "Icons/Machines/default", dw, &mut cur)
                    .map(|x| (x, "Icons/Machines/default"))
            });
        if let Some(((spr, sw, _), used)) = body {
            art.body = Some(spr);
            art.body_src_w = sw;
            // 카트리지·램프 겹침 자리 (같은 이름 .png.txt 의 slot1·slot2·led)
            let mut tp = [0u8; 84];
            let un = used.len();
            tp[..un].copy_from_slice(used.as_bytes());
            tp[un..un + 8].copy_from_slice(b".png.txt");
            let tpath = core::str::from_utf8(&tp[..un + 8]).unwrap_or("");
            let tl = vol
                .as_mut()
                .and_then(|v| usbmenu::read_path(&mut **v, tsc_hz, pb.scratch, tpath, pb.file));
            let ttxt: Option<&[u8]> = match tl {
                Some(l) => Some(&pb.file[..l]),
                None => shell::sysdesk::embedded(tpath),
            };
            if let Some(tb) = ttxt {
                let text = core::str::from_utf8(tb).unwrap_or("");
                for (i, key) in ["slot1", "slot2"].into_iter().enumerate() {
                    art.slot_at[i] = txt_get(text, key).map(|v| (v[0], v[1]));
                }
            }
        }
        pb.sv_art = art;
    }
    /// 구워 둔 방 그림을 한 걸음 더 읽는다 (배치 탭이 열려 있는 동안 프레임마다). 다 읽었으면 참.
    /// 처음 부를 때 파일 머리를 보고 자리(큰 그림 약 42 MB)를 잡는다 — 파일이 없거나 자리가 없으면 그 뒤로는 아무것도 안 하고 옛 그림을 쓴다.
    /// 읽기는 IO 코어가 하고, 한 번에 2 ms 어치 조각만 받아 넣는다 (MSX 와 소리를 막지 않게)
    fn room_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        env: &mut FrameEnv<'_>,
        usbio: &mut Option<io_boot::Storage>,
        aw: u32,
        ah: u32,
    ) -> bool {
        // 읽는 동안 MSX 를 돌리려면 `self` 를 통째로 써야 해서 그림 자리를 잠깐 꺼내 둔다
        let Some(mut pb) = self.pics.take() else {
            return false;
        };
        let ready = self.room_step_in(&mut pb, t, tsc_hz, env, usbio, (aw, ah));
        self.pics = Some(pb);
        ready
    }

    fn room_step_in(
        &mut self,
        pb: &mut PicBufs,
        t: &BspToken,
        tsc_hz: u64,
        env: &mut FrameEnv<'_>,
        usbio: &mut Option<io_boot::Storage>,
        (aw, ah): (u32, u32),
    ) -> bool {
        use shell::room3d::{HEAD0, Info, Room};
        const PATH: &str = "Icons/Room3D/room.pan";
        const TAG: u32 = 0x5233_0000; // 'R3'
        let bgr = self.disp.scr.bgr;
        if pb.room.as_ref().is_some_and(Room::ready) {
            return true;
        }
        if pb.room.as_ref().is_some_and(Room::failed) || (pb.room.is_none() && pb.room_tried) {
            return false;
        }
        // 넘겨받은 USB 에서만 읽는다. 펌웨어 길(나눠 줄 코어 없음)에서 35 MB 를 읽으면 MSX·소리가 끊겨 옛 그림을 씀
        if usbio.is_none() {
            return false;
        }
        // 읽기가 실패한 뒤에는 0.5 초 쉬었다가 다시 (폴더형 가상 하드가 읽는 동안은 "바쁨" 이 올 수 있다)
        if hal::time::tsc() < pb.room_wait {
            return false;
        }
        // 실패한 읽기가 0.2 초 넘게 막혔으면 되풀이하지 않는다 (응답 없는 USB 에서 MSX 가 거듭 서지 않게)
        let stall = tsc_hz / 5;
        if pb.room.is_none() {
            let ta = hal::time::tsc();
            // 답을 기다리는 동안에도 MSX·소리가 돌게 `usb_job` 으로 읽는다 (2026-12-28: 저장이 뒤에서 돌 때 최대 2분 설 수 있었음)
            let scratch = &mut *pb.scratch;
            let info = self
                .usb_job(env, usbio, |vol| vol.read(tsc_hz, TAG, PATH, 0, HEAD0, scratch))
                .flatten()
                .filter(|&n| n == HEAD0)
                .and_then(|_| Info::parse(&pb.scratch[..HEAD0]));
            let Some(info) = info else {
                pb.room_miss += 1;
                pb.room_wait = hal::time::tsc() + tsc_hz / 2;
                pb.room_tried = pb.room_miss >= shell::room3d::MISS_MAX || hal::time::tsc().wrapping_sub(ta) > stall;
                return false;
            };
            pb.room_tried = true;
            pb.room_t0 = hal::time::tsc();
            let made = (|| {
                Room::new(
                    info,
                    hal::uefi::alloc_pages_fit(t, &ROOM_KEEP[0], info.pano_off as usize)?,
                    kept_slice::<u32>(t, &ROOM_KEEP[1], info.pano_px())?,
                    kept_slice::<u32>(t, &ROOM_KEEP[2], info.bak_px())?,
                    kept_slice::<u32>(t, &ROOM_KEEP[3], (aw * ah) as usize)?,
                    kept_slice::<i32>(t, &ROOM_KEEP[4], aw as usize * 3)?,
                    bgr,
                )
            })();
            pb.room = made;
            pb.room_nomem = pb.room.is_none();
        }
        let Some(room) = pb.room.as_mut() else {
            return false;
        };
        let (t0, lim) = (hal::time::tsc(), tsc_hz / 500);
        let mut n = 0u32;
        let scratch = &mut *pb.scratch;
        self.usb_job(env, usbio, |vol| {
            room.load_step(
                &mut |off, dst| {
                    n = n.wrapping_add(1);
                    let len = dst.len().min(io_boot::CH);
                    vol.read(tsc_hz, TAG | (n & 0xffff), PATH, off, len, dst)
                },
                scratch,
                &mut || hal::time::tsc().wrapping_sub(t0) < lim,
            );
        });
        pb.room_worst = pb.room_worst.max(hal::time::tsc().wrapping_sub(t0));
        // 읽은 만큼을 25 % 마다 남김 (다 읽기 전에 창을 닫아도 어디까지 갔는지 보이게)
        if room.misses() > 0 {
            pb.room_wait = hal::time::tsc() + tsc_hz / 2;
            if hal::time::tsc().wrapping_sub(t0) > stall {
                room.give_up();
            }
        }
        room.ready()
    }
    /// 그림 풀이 자리를 처음 쓸 때 한 번 잡는다 (파일·압축 자료·풀린 줄 자료·원본 RGBA·키보드 도안·시스템 보기 줄인 그림)
    fn alloc_pics(t: &BspToken) -> Option<PicBufs> {
        Some(PicBufs {
            file: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[0], 300_000)?,
            idat: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[1], 300_000)?,
            raw: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[2], 4_200_000)?,
            tmp: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[3], 4_200_000)?,
            scratch: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[4], io_boot::CH)?,
            kb: hal::uefi::alloc_pages_fit(
                t,
                &PIC_KEEP[5],
                (shell::kbdlay::GW * shell::kbdlay::GH * 4) as usize,
            )?,
            kb_wh: (0, 0),
            kb_lay: usize::MAX,
            sv_store: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[6], 6_000_000)?,
            sv_art: shell::sysdesk::Art::new(),
            sv_key: (0, 0),
            mm: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[7], 65_536)?,
            thumb: hal::uefi::alloc_pages_fit(t, &PIC_KEEP[8], (SV_TW * SV_TH * 4) as usize)?,
            thumb_ok: false,
            thumb_gen: 0,
            room: None,
            room_tried: false,
            room_wait: 0,
            room_nomem: false,
            room_miss: 0,
            room_t0: 0,
            room_worst: 0,
            room_shown: 0,
            front: &mut [],
            front_kinds: None,
            front_pic: [None; shell::midifront::MAX],
            front_done: None,
        })
    }
    /// 키보드 도안(`Icons\Keyboard\<그림 종류 파일>`)을 USB 에서 읽어 RGBA 로 푼다 (종류마다 한 번만 시도). 없거나 크면 키 칸을 직접 그림
    fn load_kb_pic(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usb: Option<&mut io_boot::Storage>,
        lay: usize,
    ) {
        if self.pics.as_ref().is_some_and(|p| p.kb_lay == lay) {
            return;
        }
        if self.pics.is_none() {
            let Some(pb) = Self::alloc_pics(t) else {
                return;
            };
            self.pics = Some(pb);
        }
        let Some(pb) = self.pics.as_mut() else { return };
        pb.kb_lay = lay;
        pb.kb_wh = (0, 0);
        let vol: Option<&mut dyn usbmenu::Vol> = match usb {
            Some(st) => Some(st as &mut dyn usbmenu::Vol),
            None => self
                .link
                .fwv
                .as_deref_mut()
                .map(|f| f as &mut dyn usbmenu::Vol),
        };
        let Some(vol) = vol else { return };
        let mut path = [0u8; 48];
        let (dir, file) = (
            "Icons/Keyboard/",
            shell::kbdlay::LAYS[lay.min(shell::kbdlay::LAYS.len() - 1)].file,
        );
        path[..dir.len()].copy_from_slice(dir.as_bytes());
        path[dir.len()..dir.len() + file.len()].copy_from_slice(file.as_bytes());
        let Ok(path) = core::str::from_utf8(&path[..dir.len() + file.len()]) else {
            return;
        };
        let Some(n) = usbmenu::read_path(vol, tsc_hz, pb.scratch, path, pb.file) else {
            return;
        };
        if let Some((w, h, _)) = shell::pngdec::load_rgba_big(
            &pb.file[..n],
            pb.kb,
            shell::kbdlay::GW,
            shell::kbdlay::GH,
            pb.idat,
            pb.raw,
        ) && (w, h) == (shell::kbdlay::GW, shell::kbdlay::GH)
        {
            pb.kb_wh = (w, h);
        }
    }
    /// 단축키 편집기 창 열기 (9.0.23 `fe_tools.inc` 대화 창 8, `shell::scwin`): 화면을 올리고 상태를 만든다
    fn sced_open(&mut self, t: &BspToken) -> ScRun {
        self.win_open(t);
        ScRun {
            win: shell::scwin::ScWin::new(),
            redraw: true,
            done: false,
        }
    }
    /// 단축키 편집기 창의 한 프레임: 다시 그릴 일이 있으면 그리고(바뀐 줄만 — 창 틀 자리만 올림), 키·마우스를 받아 표를 고친다.
    /// 새 조합을 기다리는 동안은 단축키도 그 키로(`HotMode::Off`), 아니면 F10(메뉴)만 먼저 — 편집 키(Del·Enter …)가 지금 단축키에 가로채이지 않게.
    /// 표가 바뀌면 곧바로 실행 중인 키보드·창의 단축키 거르개에 넣고 설정(`cur.shortcuts`)에 올린다 — 자동 저장이 설정과 단축키 글 파일을 함께 쓴다 (9.0.23 `settings_changed`).
    /// 닫히면 `run.done`
    fn sced_step(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut ScRun,
    ) {
        mk.topic = shell::scrhelp::SHORTCUT;
        use shell::scwin::Ev;
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            let tab = self.hid.kb.shortcuts;
            let ptr = self.ptr_draw(sc);
            self.disp
                .paint(t, ptr, |cv| run.win.draw(cv, &font::SMALL, sc, &tab));
        }
        mk.hot_mode(if run.win.capturing() {
            shell::keys::HotMode::Off
        } else {
            shell::keys::HotMode::MenuOnly
        });
        let mut tab = self.hid.kb.shortcuts;
        let ev = match mk.poll_chord(t, usb) {
            Some(k) => run.win.key(&mut tab, k, mk.hot_mods()),
            None => match self.win_ptr() {
                Some(p) => run.win.mouse(&mut tab, &p),
                None => return,
            },
        };
        match ev {
            Ev::None => {}
            Ev::Redraw => run.redraw = true,
            Ev::Changed => {
                run.redraw = true;
                self.hid.kb.shortcuts = tab;
                self.cur.shortcuts = Some(tab);
                mk.set_sc(tab);
            }
            Ev::Close => run.done = true,
        }
    }
    /// 키 편집기 창 열기(9.0.23 fe_keyed.inc): 화면을 올리고 상태를 만든다. 처음 고른 키 = "1"
    fn keyed_open(&mut self, t: &BspToken, name: &str, era: usize) -> KeyedRun {
        self.win_open(t);
        let mach_lay = shell::kbdlay::machine_lay(
            name,
            era,
            self.hid.kb.input.km.mkbd == shell::keymap::KBD_JP,
        );
        let def_view = mach_lay != shell::kbdlay::V_JP1 && self.cur.key_view_def(name);
        let sel = shell::kbdlay::first_pick(
            shell::kbdlay::LAYS[if def_view {
                shell::kbdlay::V_JP1
            } else {
                mach_lay
            }]
            .keys,
        );
        KeyedRun {
            status: "",
            sel,
            mach_lay,
            def_view,
            geo: Default::default(),
            capture: false,
            ask: None,
            dirty: false,
            redraw: true,
            done: false,
        }
    }
    /// 키 편집기 창의 한 프레임 (9.0.23 `draw_keyed`·`keyed_key`): MSX 키보드에서 방향 키로 키를 고르고(←→↑↓), Enter = 그 MSX 키로 쓸 PC 키를 누름,
    /// Del = 이 MSX 키로 바꾼 PC 키를 기본으로, F5 = 모두 기본으로, Esc = 닫기(바꾼 것이 있으면 설정에 저장). 이미 다른 MSX 키로 정한 PC 키면 묻는다(Enter·Y 예 / Esc·N 아니오).
    /// 바꾸면 곧바로 키보드에 넣는다. 닫히면 `run.done`
    #[allow(clippy::too_many_arguments)]
    fn keyed_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        pers: &mut usbmenu::Persist,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut KeyedRun,
        name: &str,
    ) {
        mk.topic = shell::scrhelp::KEYEDIT;
        use shell::{kbdlay, keyed};
        let lay = if run.def_view {
            kbdlay::V_JP1
        } else {
            run.mach_lay
        };
        let keys = kbdlay::LAYS[lay].keys;
        self.load_kb_pic(t, tsc_hz, usb.as_deref_mut(), lay);
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            let changed = self.hid.remap.iter().filter(|&&c| c != 0).count();
            let pic = self
                .pics
                .as_ref()
                .filter(|p| p.kb_wh.0 > 0)
                .map(|p| (&*p.kb, p.kb_wh.0, p.kb_wh.1));
            let toggle = run.mach_lay != kbdlay::V_JP1;
            let view = keyed::View {
                km: &self.hid.kb.input.km,
                sel: run.sel,
                lay,
                toggle,
                def_view: run.def_view,
                capture: run.capture,
                ask: run.ask,
                machine: name,
                changed,
                status: run.status,
                pic,
            };
            let ptr =
                self.menu
                    .wptr
                    .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
            self.disp.paint(t, ptr, |cv| {
                keyed::draw(cv, &font::SMALL, sc, &view, &mut run.geo)
            });
        }
        // 키가 없으면 마우스 (9.0.23 `hc_sel`·`hc_km_view`) — 마우스도 키 코드로 바꿔 같은 길로
        mk.hot_mode(if run.capture {
            shell::keys::HotMode::Off
        } else {
            shell::keys::HotMode::All
        }); // PC 키를 잡는 동안은 단축키도 그 키로
        let key = match mk.poll_raw(t, usb.as_deref_mut()) {
            Some(k) => k,
            None => {
                let Some(m) = self.win_ptr() else { return };
                run.redraw = true;
                if m.press & 2 != 0 {
                    0x01 // 오른쪽 단추 = Esc (PC 키 기다리기·묻기도 그만둠)
                } else if m.wheel != 0 && (run.capture || run.ask.is_some()) {
                    if m.wheel > 0 { 0xC8 } else { 0xD0 } // 기다리는 중의 휠은 그 키 (9.0.23 `ui_press`)
                } else if m.wheel != 0 {
                    for _ in 0..m.wheel.unsigned_abs().min(15) {
                        run.sel =
                            kbdlay::move_sel(keys, run.sel, 0, if m.wheel > 0 { -1 } else { 1 });
                    }
                    return;
                } else {
                    let none_shown = keys[run.sel.min(keys.len() - 1)].code == 0xFF
                        || self.hid.remap.contains(&0xFF);
                    let click = m.press & 1 != 0;
                    match keyed::hit(
                        &run.geo,
                        keys,
                        none_shown,
                        m.x.max(0) as u32,
                        m.y.max(0) as u32,
                    ) {
                        // 고른 키를 누르면 Enter, 다른 키는 가리키거나 누르면 고름
                        Some(keyed::Hit::Key(i)) if click && i == run.sel => 0x1C,
                        Some(keyed::Hit::Key(i)) if click || m.moved => {
                            run.sel = i;
                            return;
                        }
                        Some(keyed::Hit::View(def)) if click && def != run.def_view => 0x0F,
                        _ => return,
                    }
                }
            }
        };
        run.redraw = true;
        let code = keys[run.sel.min(keys.len() - 1)].code;
        if let Some((pc, _)) = run.ask {
            // 이미 쓰는 PC 키: Enter·Y = 예(이 MSX 키로 바꿈), Esc·N = 아니오
            match key {
                0x1C | 0x9C | 0x15 => {
                    self.hid.remap[usize::from(pc)] = code;
                    self.hid.kb.set_remap(&self.hid.remap);
                    run.dirty = true;
                    run.status = tr(S::Changed);
                    run.ask = None;
                }
                0x01 | 0x31 => run.ask = None,
                _ => {}
            }
            return;
        }
        if run.capture {
            run.capture = false;
            if key == 0x01 {
                run.status = "";
            } else if keyed::fixed(key) {
                run.status = tr(S::KmShift);
            } else {
                let cur = self.hid.remap[usize::from(key)];
                if cur != 0 && cur != code {
                    run.ask = Some((key, cur));
                } else {
                    if self.hid.kb.input.km.default_code(usize::from(key)) == code {
                        // 기본 키로 되돌림 = 이 MSX 키에 따로 붙여 둔 다른 PC 키도 모두 원래대로 (9.0.23 `keyed_key` 3.8.4)
                        self.hid
                            .remap
                            .iter_mut()
                            .filter(|c| **c == code)
                            .for_each(|c| *c = 0);
                        self.hid.remap[usize::from(key)] = 0;
                    } else {
                        self.hid.remap[usize::from(key)] = code;
                    }
                    self.hid.kb.set_remap(&self.hid.remap);
                    run.dirty = true;
                    run.status = tr(S::Changed);
                }
            }
            return;
        }
        match key {
            0xC8 | 0x48 => run.sel = kbdlay::move_sel(keys, run.sel, 0, -1),
            0xD0 | 0x50 => run.sel = kbdlay::move_sel(keys, run.sel, 0, 1),
            0xCB | 0x4B => run.sel = kbdlay::move_sel(keys, run.sel, -1, 0),
            0xCD | 0x4D => run.sel = kbdlay::move_sel(keys, run.sel, 1, 0),
            // Home = 첫 키, End = 맨 아래 "안 보냄" 칸 (9.0.23 `keyed_key`)
            0xC7 => run.sel = kbdlay::first_sel(keys),
            0xCF => run.sel = keys.len() - 1,
            0x0F if run.mach_lay != kbdlay::V_JP1 => {
                // Tab: 기본 그림 ↔ 기종 그림 (고른 키는 "1" 로 돌아감)
                run.def_view = !run.def_view;
                let next = if run.def_view {
                    kbdlay::V_JP1
                } else {
                    run.mach_lay
                };
                run.sel = kbdlay::first_pick(kbdlay::LAYS[next].keys);
                // 기종마다 기억 — 닫을 때 키 배치와 함께 저장
                self.cur.set_key_view_def(name, run.def_view);
                run.dirty = true;
            }
            0x1C | 0x9C => {
                run.status = "";
                run.capture = true;
            }
            0xD3 => {
                // Del: 이 MSX 키로 바꾼 PC 키를 기본으로
                for c in self.hid.remap.iter_mut().filter(|c| **c == code) {
                    *c = 0;
                }
                self.hid.kb.set_remap(&self.hid.remap);
                run.dirty = true;
                run.status = tr(S::Changed);
            }
            0x3F => {
                // F5: 모두 기본으로
                self.hid.remap = [0; 256];
                self.hid.kb.set_remap(&self.hid.remap);
                run.dirty = true;
                run.status = tr(S::Changed);
            }
            0x01 => {
                if run.dirty {
                    // 닫을 때 바꾼 것을 설정에 저장 (9.0.23 은 설정이 바뀔 때마다 자동 저장)
                    run.status = match usb {
                        None => match self.link.fwv.as_deref_mut() {
                            Some(f) => {
                                blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                                    self.cur.key_remap = Some(self.hid.remap);
                                    self.audio.mixer.store(&mut self.cur);
                                    pers.save_settings(f, tsc_hz, &mut [], &self.cur)
                                })
                            }
                            None => tr(S::SaveFailNoUsb),
                        },
                        Some(st) => {
                            self.cur.key_remap = Some(self.hid.remap);
                            self.audio.mixer.store(&mut self.cur);
                            self.save_from_window(t, tsc_hz, st, pers)
                        }
                    };
                }
                run.done = true;
            }
            _ => {}
        }
    }
    /// 시스템 보기 창 열기(S2e-1): 진단 글 `buf` 를 줄 목록으로 나누고 화면을 올린다. 시험판은 첫 줄 = 진단 저장(DIAG.TXT — 사용자가 고른 저장, 옵트인). 제품판은 보기만.
    fn sys_open<'b>(&mut self, t: &BspToken, buf: &'b [u8]) -> SysRun<'b> {
        self.win_open(t);
        // 모니터 안에 비출 지금 MSX 화면을 작게 따 둔다 (방금 올린 뒤 버퍼에서)
        if self.pics.is_none() {
            self.pics = Self::alloc_pics(t);
        }
        if let Some(pb) = self.pics.as_mut() {
            let (x0, y0, ow, oh) = (
                self.disp.scr.x0,
                self.disp.scr.y0,
                self.disp.scr.out_w.max(1),
                self.disp.scr.out_h.max(1),
            );
            let w = self.disp.mn.w;
            for ty in 0..SV_TH {
                for tx in 0..SV_TW {
                    let (sx, sy) = (x0 + tx * ow / SV_TW, y0 + ty * oh / SV_TH);
                    let px = self
                        .disp
                        .back
                        .get((sy * w + sx) as usize)
                        .copied()
                        .unwrap_or(0);
                    let o = ((ty * SV_TW + tx) * 4) as usize;
                    pb.thumb[o..o + 4].copy_from_slice(&px.to_le_bytes());
                }
            }
            pb.thumb_ok = true;
            pb.thumb_gen = pb.thumb_gen.wrapping_add(1);
            // 방 그림: 지난번에 못 읽었으면 창을 다시 열 때 한 번 더 해 본다
            if pb.room.is_none() && !pb.room_nomem {
                pb.room_tried = false;
            }
            if let Some(r) = pb.room.as_mut() {
                r.retry();
            }
            (pb.room_wait, pb.room_miss) = (0, 0);
        }
        SysRun {
            buf,
            view: shell::sysview::SysView::default(),
            fed: u64::MAX,
            redraw: true,
            done: false,
            snap: None,
            wk: [[0; shell::perf::HIST_N]; WK_MAX],
            wk_used: 0,
            wk_n: 0,
            mh: [0; shell::perf::HIST_N],
            mh_n: 0,
            mem: None,
            ioh: [0; shell::perf::HIST_N],
            ioh_n: 0,
            io_r: 0,
            io_w: 0,
            io_prev: None,
            io_rows: [shell::sysview::IoRow {
                at_s: 0,
                write: false,
                ms: 0,
                path: [0; 40],
                plen: 0,
            }; io_boot::iostat::RING_N],
            io_rn: 0,
            temp: None,
        }
    }
    /// 시스템 보기 창의 한 프레임 (9.0.23 `draw_sysperf`·`draw_sysview`): 탭 1 성능(CPU 이름·본체 코어 사용률 최근 60 초·기준 속도·MSX 속도)과 탭 2 배치(책상 위 지금 꽂힌 주변기기).
    /// Tab·1·2 = 탭, ↑↓ = 성능 쪽 항목, Esc = 닫기. 시험판은 Enter = 진단 저장. 사용률 기록은 1 초마다 바뀌므로 그때마다 다시 그림
    #[allow(clippy::needless_option_as_deref, clippy::too_many_arguments)] // 제품판에서는 여기가 usb 의 마지막 쓰임 (시험판은 진단 저장도 씀)
    fn sys_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        mk: &mut MenuKeys,
        env: &mut FrameEnv<'_>,
        usbio: &mut Option<io_boot::Storage>,
        sc: u32,
        run: &mut SysRun<'_>,
        name: &str,
        len: (usize, usize),
        desk: (bool, u8),
    ) {
        mk.topic = shell::scrhelp::SYSVIEW;
        // 실제 시간 1 초마다 — MSX 프레임으로 세면 MSX 가 멈춘 동안(일시 정지·전면창) 현재 상태가 비거나 굳는다
        let sec = hal::time::tsc() / tsc_hz.max(1);
        if sec != run.fed {
            run.fed = sec;
            run.redraw = true;
            run.temp = cpu_temp_c();
            // 1 초마다: 일꾼 코어 사용률(rt-sched 누적 값의 차)과 메모리 사용률을 기록에 보탠다
            let snap = POOL.snapshot();
            if let Some(prev) = run.snap.as_ref() {
                let u = snap.usage_since(prev);
                run.wk_used = u.workers.min(WK_MAX);
                for (k, h) in run.wk.iter_mut().enumerate().take(run.wk_used) {
                    h.copy_within(1.., 0);
                    h[shell::perf::HIST_N - 1] = (u.worker_permille[k] / 10).min(100) as u8;
                }
                run.wk_n = (run.wk_n + 1).min(shell::perf::HIST_N);
            }
            run.snap = Some(snap);
            if let Some(pb) = self.pics.as_mut() {
                run.mem = hal::uefi::memory_totals(t, pb.mm);
            }
            if let Some((tot, free)) = run.mem {
                run.mh.copy_within(1.., 0);
                run.mh[shell::perf::HIST_N - 1] = (tot.saturating_sub(free) * 100)
                    .checked_div(tot)
                    .unwrap_or(0)
                    .min(100) as u8;
                run.mh_n = (run.mh_n + 1).min(shell::perf::HIST_N);
            }
            // 디스크: IO 코어가 쌓은 USB 파일 접근 누적값의 1 초 차이 → 활성 시간 %·읽기/쓰기 횟수, 그리고 최근 접근 기록
            {
                let (now, tot) = (hal::time::tsc(), io_boot::iostat::totals());
                if let Some((t0, p0)) = run.io_prev {
                    let dt = now.wrapping_sub(t0).max(1);
                    run.ioh.copy_within(1.., 0);
                    run.ioh[shell::perf::HIST_N - 1] = (tot
                        .busy_tsc
                        .saturating_sub(p0.busy_tsc)
                        .saturating_mul(100)
                        / dt)
                        .min(100) as u8;
                    run.ioh_n = (run.ioh_n + 1).min(shell::perf::HIST_N);
                    run.io_r = tot.reads.wrapping_sub(p0.reads);
                    run.io_w = tot.writes.wrapping_sub(p0.writes);
                }
                run.io_prev = Some((now, tot));
                let mut ents = [io_boot::iostat::Entry {
                    at: 0,
                    dur: 0,
                    write: false,
                    path: [0; 40],
                    plen: 0,
                }; io_boot::iostat::RING_N];
                let n = io_boot::iostat::recent(&mut ents);
                let (hz, per_ms) = (tsc_hz.max(1), (tsc_hz / 1000).max(1));
                for (o, e) in run.io_rows.iter_mut().zip(ents.iter()).take(n) {
                    *o = shell::sysview::IoRow {
                        at_s: (e.at / hz) as u32,
                        write: e.write,
                        ms: (e.dur / per_ms) as u32,
                        path: e.path,
                        plen: e.plen as u8,
                    };
                }
                run.io_rn = n;
            }
        }
        // 배치 탭: 구워 둔 방 그림을 조금씩 읽고(다 읽으면 그때 화면이 바뀜), 고개를 돌린 뒤의 고운 그림을 이어서 그린다
        let room_area = shell::sysview::scene_area(self.disp.mn.w, self.disp.mn.h, &font::SMALL, sc);
        let mut room_on = false;
        if run.view.tab == 1 {
            let was = self.pics.as_ref().is_some_and(|pb| pb.room.as_ref().is_some_and(shell::room3d::Room::ready));
            room_on = self.room_step(t, tsc_hz, env, usbio, room_area.2, room_area.3);
            if room_on != was {
                run.redraw = true;
            }
            // 읽는 동안의 알림은 10 % 바뀔 때마다만 다시 그림
            if let Some(pb) = self.pics.as_mut() {
                let now = match pb.room.as_ref() {
                    Some(r) if r.failed() => 255,
                    Some(r) if !r.ready() => r.percent() / 10 + 1,
                    _ => 0,
                };
                if pb.room_shown != now {
                    pb.room_shown = now;
                    run.redraw = true;
                }
            }
            if room_on
                && !run.redraw
                && let Some(room) = self.pics.as_mut().and_then(|pb| pb.room.as_mut())
            {
                let (t0, lim) = (hal::time::tsc(), tsc_hz / 800);
                if room.frame(room_area.2, room_area.3, &mut || hal::time::tsc().wrapping_sub(t0) < lim) {
                    run.redraw = true;
                }
            }
        }
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            // 배치 탭: USB 그림(Icons\Sysview·Machines)을 읽어 책상 장면으로 (없으면 간단한 내장 그림)
            // 구운 방 그림이 있으면(읽는 중이거나 다 읽음) 옛 그림 조각은 읽지 않는다
            let room_here = self
                .pics
                .as_ref()
                .is_some_and(|pb| pb.room.as_ref().is_some_and(|r| !r.failed()));
            if run.view.tab == 1 && !room_here {
                let area =
                    shell::sysview::scene_area(self.disp.mn.w, self.disp.mn.h, &font::SMALL, sc);
                let k = shell::sysdesk::scene_k(area.2, area.3);
                self.load_sv_art(t, tsc_hz, usbio.as_mut(), name, k);
            }
            let mut cpu = [0u8; 48];
            let cn = hal::cpuinfo::brand_string(&mut cpu);
            let cpu_name = core::str::from_utf8(&cpu[..cn]).unwrap_or("");
            let mut wks: [Option<&[u8]>; WK_MAX] = [None; WK_MAX];
            for (k, o) in wks.iter_mut().enumerate().take(run.wk_used) {
                *o = Some(&run.wk[k][shell::perf::HIST_N - run.wk_n..]);
            }
            let p = shell::sysview::PerfIn {
                cpu_name,
                tsc_hz,
                hist: &self.perf.hist,
                n: self.perf.hist_n,
                speed: self.pace.speed_pct as u32,
                workers: &wks[..run.wk_used],
                logical: CORES.load(core::sync::atomic::Ordering::Relaxed),
                mem: run.mem,
                mem_hist: &run.mh,
                mem_n: run.mh_n,
                io_hist: &run.ioh,
                io_n: run.ioh_n,
                io_r: run.io_r,
                io_w: run.io_w,
                io_rows: &run.io_rows[..run.io_rn],
                temp_c: run.temp,
            };
            // 배치: 꽂힌 카트리지·디스크·카세트 (이름이 있는 것만)
            let mut lab = [[0u8; 24]; 6];
            let mut val = [[0u8; 40]; 6];
            let (mut ln_, mut vn) = ([0usize; 6], [0usize; 6]);
            let mut n = 0usize;
            let sl = tr(S::OvSlot).as_bytes();
            for (k, rom) in self.cs.sram_rom.iter().copied().enumerate().take(2) {
                if rom.1 > 0 && n < 6 {
                    let m = sl.len().min(20);
                    lab[n][..m].copy_from_slice(&sl[..m]);
                    lab[n][m] = b' ';
                    lab[n][m + 1] = b'1' + k as u8;
                    ln_[n] = m + 2;
                    vn[n] = base40(&rom.0[..rom.1], &mut val[n]);
                    n += 1;
                }
            }
            for (dk, (l, bytes)) in [(len.0, &self.cs.pick_name), (len.1, &self.cs.pick_name_b)]
                .into_iter()
                .enumerate()
            {
                if l > 0 && n < 6 {
                    let d = tr(S::OvDrive).as_bytes();
                    let m = d.len().min(20);
                    lab[n][..m].copy_from_slice(&d[..m]);
                    lab[n][m] = b' ';
                    lab[n][m + 1] = b'A' + dk as u8;
                    ln_[n] = m + 2;
                    vn[n] = base40(&bytes[..l.min(io_svc::PATH_MAX)], &mut val[n]);
                    n += 1;
                }
            }
            let items: [(&str, &str); 6] = core::array::from_fn(|i| {
                (
                    core::str::from_utf8(&lab[i][..ln_[i]]).unwrap_or(""),
                    core::str::from_utf8(&val[i][..vn[i]]).unwrap_or(""),
                )
            });
            let d = shell::sysview::DeskIn {
                machine: name,
                items: &items[..n],
                midi: None,
            };
            let mut chip = [0u8; 40];
            let mut cw = Cursor { b: &mut chip, n: 0 };
            let st = "";
            if st.is_empty() {
                let _ = write!(cw, "{}x{}", self.disp.mn.w, self.disp.mn.h);
            } else {
                let _ = cw.write_str(st);
            }
            let cnn = cw.n;
            let mut nm_a = [0u8; 40];
            let mut nm_b = [0u8; 40];
            let mut nm_t = [0u8; 40];
            let mut nm_c = [[0u8; 40]; 8];
            let (la, lb) = (
                base40(&self.cs.pick_name[..len.0.min(io_svc::PATH_MAX)], &mut nm_a),
                base40(
                    &self.cs.pick_name_b[..len.1.min(io_svc::PATH_MAX)],
                    &mut nm_b,
                ),
            );
            let tn = self.cs.tape_name;
            let lt = base40(&tn.0[..tn.1.min(io_svc::PATH_MAX)], &mut nm_t);
            let mut lc = [0usize; 8];
            for (i, rom) in self.cs.sram_rom.iter().copied().enumerate().take(8) {
                if self.m.dev.slots.carts.get(i).is_some_and(Option::is_some) {
                    lc[i] = if rom.1 > 0 {
                        base40(&rom.0[..rom.1], &mut nm_c[i])
                    } else {
                        3
                    };
                    if rom.1 == 0 {
                        nm_c[i][..3].copy_from_slice(b"ROM");
                    }
                }
            }
            let bus = self.m.dev.ext.synth.midibus.as_deref().unwrap_or(MM_EMPTY.get());
            let mut units = [None; 3];
            let mut un = 0;
            for dv in bus.dev.iter().take(bus.n) {
                if dv.kind != msx_core::mididev::MDK_NONE
                    && dv.kind != msx_core::mididev::MDK_FILE
                    && un < 3
                {
                    let full = tr(shell::propwin::PropWin::kind_name(dv.kind));
                    let cut = full
                        .find(" /")
                        .or_else(|| full.find(" ("))
                        .unwrap_or(full.len());
                    units[un] = Some(shell::sysdesk::MidiUnit {
                        mt32: dv.kind == msx_core::mididev::MDK_MT32,
                        name: &full[..cut],
                    });
                    un += 1;
                }
            }
            let drives = if self
                .m
                .dev
                .slots
                .carts
                .iter()
                .flatten()
                .any(|c| matches!(c.mapper, Mapper::Vhd))
            {
                2
            } else if self.m.dev.media.fdc_kind != 0 {
                self.m.dev.media.fdc.ndrives.clamp(0, 2) as u8
            } else {
                0
            };
            fn s_(b: &[u8; 40], n: usize) -> Option<&str> {
                core::str::from_utf8(&b[..n]).ok().filter(|_| n > 0)
            }
            // 마우스·조이스틱: 포트에 꽂힌 것만 ("1: …" — 9.0.23 과 같은 글)
            let mport = self.hid.inp.st.mouse_port; // -1 끔 · 0 포트 1 · 1 포트 2
            let mut tx_m = shell::toolwin::Txt::<48>::new();
            if mport >= 0 {
                tx_m.push(if mport == 0 { "1: " } else { "2: " })
                    .push(shell::browse_ui::pick(
                        "MSX 마우스",
                        "MSX mouse",
                        "MSXマウス",
                    ));
            }
            let mut tx_j = [
                shell::toolwin::Txt::<48>::new(),
                shell::toolwin::Txt::<48>::new(),
            ];
            let mut joy_on = [false; 2];
            for q in 0..2usize {
                let md = self.hid.inp.st.joy.mode[q];
                if i16::from(mport) == q as i16 || md == 0 {
                    continue;
                }
                joy_on[q] = true;
                tx_j[q].push(if q == 0 { "1: " } else { "2: " });
                tx_j[q].push(match md {
                    1 => {
                        shell::browse_ui::pick("키보드 조이스틱", "keyboard joystick", "キーボード")
                    }
                    2 => shell::browse_ui::pick("게임패드 1", "Gamepad 1", "ゲームパッド1"),
                    _ => shell::browse_ui::pick("게임패드 2", "Gamepad 2", "ゲームパッド2"),
                });
            }
            let dd = shell::sysdesk::DeskData {
                machine: name,
                hd: (self.link.hard.is_some() || self.link.bhd.is_some())
                    .then_some(tr(S::MbHarddisk)),
                drives,
                disk_a: s_(&nm_a, la),
                disk_b: s_(&nm_b, lb),
                tape: desk.0,
                tape_name: s_(&nm_t, lt),
                carts: core::array::from_fn(|i| s_(&nm_c[i], lc[i])),
                expand: desk.1,
                midi: units,
                mouse: (mport >= 0).then_some(tx_m.as_str()),
                joy: [
                    joy_on[0].then_some(tx_j[0].as_str()),
                    joy_on[1].then_some(tx_j[1].as_str()),
                ],
            };
            // 방 그림: 지금 꽂힌 기기 조각과 MSX 화면을 겹치고(구성이 바뀌었을 때만), 보는 방향의 그림을 만든다
            if room_on
                && let Some(pb) = self.pics.as_mut()
                && let Some(room) = pb.room.as_mut()
            {
                let thumb = pb.thumb_ok.then_some((&*pb.thumb, SV_TW, SV_TH, pb.thumb_gen));
                room.set_scene(&mut |id| shell::sysdesk::room_want(&dd, id), thumb);
                let (t0, lim) = (hal::time::tsc(), tsc_hz / 800);
                if room.frame(room_area.2, room_area.3, &mut || hal::time::tsc().wrapping_sub(t0) < lim) && !room.settled() {
                    run.redraw = true; // 고운 그림이 아직 남았다 — 다음 프레임에 이어서
                }
            }
            let scene =
                self.pics
                    .as_ref()
                    .filter(|pb| pb.sv_art.ok() || pb.room.is_some())
                    .map(|pb| shell::sysdesk::Scene {
                        store: &*pb.sv_store,
                        art: &pb.sv_art,
                        data: &dd,
                        thumb: pb.thumb_ok.then_some((&*pb.thumb, SV_TW, SV_TH)),
                        loading: match pb.room_shown {
                            0 => None,
                            255 => Some(None),
                            n => Some(Some((n - 1) * 10)),
                        },
                        room: pb.room.as_ref().filter(|_| room_on).and_then(|r| {
                            r.image().map(|(img, w, h, id)| shell::sysdesk::RoomPic {
                                img,
                                w,
                                h,
                                id,
                                pts: r.points(),
                            })
                        }),
                    });
            let ptr = self.ptr_draw(sc);
            self.disp.paint(t, ptr, |cv| {
                shell::sysview::draw(
                    cv,
                    &font::SMALL,
                    sc,
                    &run.view,
                    &p,
                    &d,
                    scene,
                    core::str::from_utf8(&chip[..cnn]).unwrap_or(""),
                )
            });
        }
        if self.win_rclick() {
            mk.esc = true; // 오른쪽 단추 = 닫기 (Esc)
        }
        let (keys, nk) = mk.poll(t, usbio.as_mut());
        for k in keys.iter().take(nk).flatten() {
            run.redraw = true;
            // 방 그림이 떠 있으면 화살표 = 고개 돌리기 (한 번에 4 도쯤), Space = 처음 자리
            if room_on
                && run.view.tab == 1
                && let Some(room) = self.pics.as_mut().and_then(|pb| pb.room.as_mut())
            {
                let (dy, dt) = match k {
                    overlay::Key::Left => (-40, 0),
                    overlay::Key::Right => (40, 0),
                    overlay::Key::Up => (0, 30),
                    overlay::Key::Down => (0, -30),
                    overlay::Key::Space => {
                        room.look = shell::room3d::Look::HOME;
                        (0, 0)
                    }
                    _ => (0, 0),
                };
                room.turn(dy, dt, room_area.2, room_area.3);
                if matches!(k, overlay::Key::Up | overlay::Key::Down) {
                    continue;
                }
            }
            match k {
                overlay::Key::Up => run.view.sel = run.view.sel.saturating_sub(1),
                overlay::Key::Down => run.view.sel = (run.view.sel + 1).min(2),
                overlay::Key::Tab => run.view.tab ^= 1,
                overlay::Key::Num(1) => run.view.tab = 0,
                overlay::Key::Num(2) => run.view.tab = 1,
                overlay::Key::Esc => run.done = true,
                _ => {}
            }
        }
    }
    /// MIDI 전면창 그림: 꽂힌 음원마다 `Icons\MidiPanel\` 의 PNG 를 USB 에서 읽어 한 자리(`pics.tmp`)에 이어 풀어 둔다.
    /// 없거나 못 풀면 그 탭은 그림 없음(기종 이름만). 돌려줌 = (그림 자리, 탭마다 (시작, 폭, 높이)). 자리는 창이 닫힌 뒤 `pics.tmp` 로 돌려놓는다
    #[allow(clippy::type_complexity)]
    fn front_pics(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usb: Option<&mut io_boot::Storage>,
        sound: [shell::midimix::DevSound; shell::midifront::MAX],
    ) -> (&'static mut [u8], [Option<(usize, u32, u32)>; shell::midifront::MAX]) {
        let mut pic = [None; shell::midifront::MAX];
        let (kinds, n) = shell::midifront::plugged(sound);
        if !kinds[..n].iter().any(|&k| shell::midifront::panel_file(k).is_some()) {
            return (&mut [], pic); // 그림이 있는 음원이 없으면 메모리를 잡지 않는다
        }
        if self.pics.is_none() {
            let Some(pb) = Self::alloc_pics(t) else {
                return (&mut [], pic);
            };
            self.pics = Some(pb);
        }
        let Some(pb) = self.pics.as_mut() else {
            return (&mut [], pic);
        };
        let vol: Option<&mut dyn usbmenu::Vol> = match usb {
            Some(st) => Some(st as &mut dyn usbmenu::Vol),
            None => self.link.fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
        };
        let buf = core::mem::take(&mut pb.tmp);
        // 같은 구성으로 다시 열면 풀어 둔 그림을 그대로 (USB 읽기·풀기는 MSX 를 수십 ms 멈추게 한다)
        if pb.front_kinds == Some(kinds) {
            return (buf, pb.front_pic);
        }
        (pb.front_kinds, pb.front_done) = (None, None);
        let Some(vol) = vol else { return (buf, pic) };
        let mut off = 0usize;
        let need = (shell::midifront::PIC_MAX_W * shell::midifront::PIC_MAX_H * 4) as usize;
        for (i, &k) in kinds[..n].iter().enumerate() {
            let Some(file) = shell::midifront::panel_file(k) else { continue };
            // 같은 종류가 앞에 있으면 그 그림을 같이 쓴다 (두 번 풀지 않음)
            if let Some(j) = kinds[..i].iter().position(|&o| o == k) {
                pic[i] = pic[j];
                continue;
            }
            if buf.len() < off + need {
                break;
            }
            let mut path = [0u8; 64];
            let (dir, nm) = (shell::midifront::PANEL_DIR, file);
            path[..dir.len()].copy_from_slice(dir.as_bytes());
            path[dir.len()..dir.len() + nm.len()].copy_from_slice(nm.as_bytes());
            let Ok(path) = core::str::from_utf8(&path[..dir.len() + nm.len()]) else { continue };
            let Some(len) = usbmenu::read_path(vol, tsc_hz, pb.scratch, path, pb.file) else { continue };
            if let Some((w, h, _)) = shell::pngdec::load_rgba_big(
                &pb.file[..len],
                &mut buf[off..],
                shell::midifront::PIC_MAX_W,
                shell::midifront::PIC_MAX_H,
                pb.idat,
                pb.raw,
            ) {
                pic[i] = Some((off, w, h));
                off += (w * h * 4) as usize;
            }
        }
        pb.front_kinds = Some(kinds);
        pb.front_pic = pic;
        (buf, pic)
    }
    /// MIDI 전면창 늘린 그림 자리 (배율 `sc` 의 전면판 크기). 처음 열 때 한 번 잡고, 배율이 커졌을 때만 다시 잡는다. 못 잡으면 빈 자리 (그때는 점째 늘려 그림)
    /// 돌려줌의 둘째 = 그 자리에 다 늘려 둔 그림의 열쇠 (있으면 다시 늘리지 않음)
    /// 전면창이 빌린 그림 자리를 돌려준다 (시스템 보기 등이 다시 쓰도록)
    /// 전면창으로 돌아가지 않게 됐을 때 (다른 단축키로 나감·리셋): 간직한 전면창·연주를 놓고 MSX 를 다시 돌린다
    fn front_abandon(&mut self, t: &BspToken) {
        self.midi.reopen = false;
        self.file_play_stop();
        self.midi.hold = false;
        if let Some((fw, _)) = self.midi.front_keep.take() {
            self.front_give_back(fw);
        }
        self.front_pick_restore(t); // 전면창에서 잠깐 바꿔 쓴 음원도 MSX 쪽 설정으로 (2026-12-28: 빠져 있어 그대로 굳었음)
        self.front_port_end();
    }

    /// 전면창을 열 때: 기종에 MIDI 단자가 없으면 기계 틀을 창이 떠 있는 동안만 쓴다. 안 붙이면 고른 음원이 탭에 안 나오고 고르기 상자가 남았다 (2026-12-28).
    /// 틀은 한번 붙이면 기계에 남고(단자가 없어 MSX 는 못 보냄), 닫을 때 롬 음원만 내려놓는다
    fn front_port_begin(&mut self, t: &BspToken) {
        let port = self.m.dev.io.midi.on || self.m.dev.sfg_midi().is_some() || self.m.dev.mm_midi().is_some();
        if !port && (self.m.dev.ext.synth.midibus.is_some() || self.midi.placed.is_some()) {
            self.midi.front_port = true;
            self.midi_refresh(t);
        }
    }

    /// 전면창을 정말 닫을 때: 잠깐 쓰던 롬 음원을 내려놓는다 (닫은 뒤에도 계산이 돌지 않게)
    fn front_port_end(&mut self) {
        if !self.midi.front_port {
            return;
        }
        self.midi.front_port = false;
        self.midi_test_stop();
        self.file_play_stop();
        self.midi.assets.cancel();
        self.gs_stash(self.cur.sc55_set.unwrap_or(0)); // 음원이 일꾼에 가 있으면 여기서 되찾음
        if let Some(e) = self.m.dev.ext.synth.mt32.take() {
            e.close();
        }
        self.m.dev.ext.synth.midi_wait = false;
        // 음원을 내려놓았으니 기계마다의 음원을 다시 정한다
        if let Some(bus) = self.m.dev.ext.synth.midibus.take() {
            msx::enable_midibus(&mut self.m, Some(bus));
        }
    }

    fn front_give_back(&mut self, fw: shell::midifront::FrontWin<'static>) {
        let (back, cache, done) = fw.into_bufs();
        if let Some(pb) = self.pics.as_mut() {
            // 그림이 있는 음원이 없어 자리를 안 빌렸으면(빈 자리) 그대로 둔다
            if !back.is_empty() {
                pb.tmp = back;
                pb.sv_key = (0, 0);
            }
            if !cache.is_empty() {
                (pb.front, pb.front_done) = (cache, done);
            }
        }
    }

    fn front_cache(&mut self, t: &BspToken, sc: u32) -> (&'static mut [u32], Option<shell::midifront::ScaleKey>) {
        let Some(pb) = self.pics.as_mut() else { return (&mut [], None) };
        let need = (shell::midifront::PANEL_W * sc * shell::midifront::PANEL_H * sc) as usize;
        if pb.front.len() < need
            && let Some(b) = hal::uefi::alloc_u32(t, need, false)
        {
            (pb.front, pb.front_done) = (b, None);
        }
        (core::mem::take(&mut pb.front), pb.front_done.take())
    }
    /// 기계가 지금 실제로 내는 음원 (MIDI 믹서·MIDI 전면창이 같이 씀)
    fn dev_sounds(&self) -> [shell::midimix::DevSound; shell::midifront::MAX] {
        use shell::midimix::DevSound;
        let gv = self.m.dev.gs_view(); // 음원이 일꾼에 가 있어도(MSX 보호) 기다리지 않고 읽는 사본

        let syn = &self.m.dev.ext.synth;
        let mut out = [DevSound::None; shell::midifront::MAX];
        for (i, s) in out.iter_mut().enumerate() {
            let is = |n: &str| gv.model == n;
            *s = match syn.midi_dev_eng[i] {
                // CM-64 는 그렇게 고른 기계(opt 2)에 CM-32P 가 붙었을 때만 (2026-12-28 — 전에는 CM-32P 롬이 있으면 MT-32·CM-32L 도 CM-64 로 나왔음)
                msx::MidiEngine::Mt32 if gv.cm && syn.midibus.as_deref().is_some_and(|b| i < b.n && b.dev[i].opt == 2) => DevSound::Cm64,
                // CM-32L 롬(기계 설정 opt 1, CM-32P 롬이 없는 opt 2): 앞면이 다른 기기 (MIDI 믹서 이름도 opt 로 정함)
                msx::MidiEngine::Mt32 if syn.midibus.as_deref().is_some_and(|b| i < b.n && b.dev[i].opt != 0) => DevSound::Cm32l,
                msx::MidiEngine::Mt32 => DevSound::Mt32,
                msx::MidiEngine::Sc55 if is("SC-88") => DevSound::Sc88,
                msx::MidiEngine::Sc55 if is("XPGS") => DevSound::Xpgs,
                msx::MidiEngine::Sc55 if is("SC-88Pro") => DevSound::Sc88Pro,
                msx::MidiEngine::Sc55 if is("VE-GS Pro") => DevSound::VeGsPro,
                msx::MidiEngine::Sc55 if is("SC-880") => DevSound::Sc880,
                msx::MidiEngine::Sc55 if is("SK-88Pro") => DevSound::Sk88Pro,
                msx::MidiEngine::Sc55 if is("SC-155") => DevSound::Sc155,
                msx::MidiEngine::Sc55 if is("SC-55ST") => DevSound::Sc55St,
                msx::MidiEngine::Sc55 if is("SC-B55") => DevSound::ScB55,
                msx::MidiEngine::Sc55 if is("SCC-1A") => DevSound::Scc1a,
                msx::MidiEngine::Sc55 if is("SC-8850") => DevSound::Sc8850,
                msx::MidiEngine::Sc55 if is("SC-8820") => DevSound::Sc8820,
                msx::MidiEngine::Sc55 if is("JV-1080") => DevSound::Jv1080,
                msx::MidiEngine::Sc55 if is("XV-3080") => DevSound::Xv3080,
                msx::MidiEngine::Sc55 if is("MV-30") => DevSound::Mv30,
                msx::MidiEngine::Sc55 if gv.sc55_mk1 => DevSound::Sc55Mk1,
                msx::MidiEngine::Sc55 => DevSound::Sc55,
                msx::MidiEngine::Gm if gv.sf2 >> i & 1 != 0 => {
                    DevSound::Sf2
                }
                msx::MidiEngine::Gm => DevSound::Fm,
                // 음원 없는 기계도 탭이 있음 (USB MIDI 장치·.mid 녹음기, 2026-12-12)
                // 소리가 안 나는 기계(읽는 중이거나 음원 객체가 없음)도 설정의 종류로 탭을 보인다 — 탭이 없으면 전면창에서 빼지도 바꾸지도 못함 (2026-12-28)
                msx::MidiEngine::None => match syn.midibus.as_deref().filter(|b| i < b.n).map(|b| (b.dev[i].kind, b.dev[i].opt)) {
                    Some((msx_core::mididev::MDK_USB, _)) => DevSound::UsbOut,
                    Some((msx_core::mididev::MDK_FILE, _)) => DevSound::MidRec,
                    Some((msx_core::mididev::MDK_MT32, opt)) => {
                        match opt {
                            0 => DevSound::Mt32,
                            2 => DevSound::Cm64,
                            _ => DevSound::Cm32l,
                        }
                    }
                    Some((msx_core::mididev::MDK_GS, opt)) => {
                        if opt != 0 { DevSound::Sf2 } else { shell::midifront::gs_of_set(self.cur.sc55_set.unwrap_or(0)) }
                    }
                    Some((msx_core::mididev::MDK_GM, opt)) => {
                        if opt != 0 { DevSound::Fm } else { DevSound::Sf2 }
                    }
                    _ => DevSound::None,
                },
            };
        }
        out
    }
    /// MIDI 믹서 창 열기 (U-15, 9.0.23 `fe_midimix.inc` 창 19): 기계 틀 값을 창에 넣고 화면을 올린다
    fn midimix_open<P: shell::screen::Par>(
        &mut self,
        t: &BspToken,
        par: &P,
        mm: &mut shell::midimix::MidiMixWin,
    ) -> MmRun {
        mm.open(self.m.dev.ext.synth.midibus.as_deref().unwrap_or(MM_EMPTY.get()));
        if self.disp.behind.is_none() {
            self.disp.scr.invalidate();
            let _ = self.disp.scr.present_with(
                self.disp.back,
                &self.m.dev.video.vdp,
                self.m.dev.video.v9.as_ref(),
                par,
            );
            self.disp.blit_all(t);
        }
        self.disp.live_dirty = None;
        MmRun {
            status: "",
            redraw: true,
            done: false,
            fed: u64::MAX,
            dirty: false,
        }
    }
    /// MIDI 믹서 창의 한 프레임: 기계마다 음량·좌우·끄기·받는 채널을 기계에 바로 넣음. 키는 세트 1 스캔 코드 그대로(9.0.23 `midimix_key`). S = 설정 저장(지금 설정 통째로).
    /// 읽어 둔 SoundFont 이름은 `midi.sf_buf`. 닫히면 `run.done`
    #[allow(clippy::too_many_arguments)]
    fn midimix_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        pers: &mut usbmenu::Persist,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        sc: u32,
        mm: &mut shell::midimix::MidiMixWin,
        run: &mut MmRun,
    ) {
        mk.topic = shell::scrhelp::MIDI_MIX;
        if let Some(msg) = Self::save_done() {
            run.status = msg;
            run.redraw = true;
        }
        let tick = self.m.frame.wrapping_add(self.midi.held_frames);
        if tick != run.fed {
            run.fed = tick; // 계기·채널 불은 프레임마다
            run.redraw = true;
        }
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            let mut env = shell::midimix::MmEnv {
                sf: sf_name_of!(self.midi),
                usb_ok: usb.as_deref().is_some_and(|u| u.has_midi()),
                recording: self.audio.midi_out.rec_pending(),
                now: (hal::time::tsc() / (tsc_hz / 1000).max(1)) as u32,
                ..Default::default()
            };
            env.sound = self.dev_sounds();
            let ptr = self.ptr_draw(sc);
            self.disp.paint(t, ptr, |cv| {
                mm.draw(
                    cv,
                    &font::SMALL,
                    sc,
                    self.m.dev.ext.synth.midibus.as_deref().unwrap_or(MM_EMPTY.get()),
                    &env,
                    run.status,
                )
            });
        }
        if self.win_rclick() {
            mk.esc = true; // 오른쪽 단추 = 닫기 (Esc)
        }
        while let Some(code) = mk.poll_raw(t, usb.as_deref_mut()) {
            run.redraw = true;
            let ev = match self.m.dev.ext.synth.midibus.as_deref_mut() {
                Some(b) => mm.key(code, b),
                None if code == 0x01 || code == 0x1C => shell::midimix::MmEvent::Close, // 기계 틀이 없음(MIDI 단자 없음): 빈 띠만
                None => shell::midimix::MmEvent::None,
            };
            // 닫을 때 바꾼 것이 있으면 자동 저장 (키마다 USB 에 쓰면 느려서)
            let save = ev == shell::midimix::MmEvent::Close && core::mem::take(&mut run.dirty);
            match ev {
                shell::midimix::MmEvent::Changed => {
                    if let Some(b) = self.m.dev.ext.synth.midibus.as_deref() {
                        self.cur.midi.store(b, self.cur.sc55_set.unwrap_or(0)); // 닫을 때 저장에 함께 나가게
                    }
                    run.dirty = true;
                    run.status = tr(S::Changed);
                }
                shell::midimix::MmEvent::Close => run.done = true,
                shell::midimix::MmEvent::None => {}
            }
            if save {
                run.status = self.midi_save(t, tsc_hz, usb.as_deref_mut(), pers);
            }
        }
    }

    /// MIDI 전면창 GM 탭 윗줄 이름 (칸마다 20 글자): GM SoundFont 칸은 고른 SoundFont 파일 이름(폴더 뺌), 그 밖은 "GS SoundFont"
    fn front_gm_name(&self) -> [[u8; 20]; shell::midifront::MAX] {
        let mut o = [*b"GS SoundFont        "; shell::midifront::MAX];
        let full = sf_name_of!(self.midi);
        let base = full.rsplit(['\\', '/']).next().unwrap_or(full).as_bytes();
        if let Some(b) = self.m.dev.ext.synth.midibus.as_deref() {
            for (i, x) in o.iter_mut().enumerate().take(b.n) {
                if b.dev[i].kind == msx_core::mididev::MDK_GM {
                    *x = [b' '; 20];
                    let n = base.len().min(20);
                    x[..n].copy_from_slice(&base[..n]);
                }
            }
        }
        o
    }

    /// MIDI 전면창 단추 판을 받는 곳에 쌓는다 (GS 롬 음원 대기열 또는 MT-32 대기열 — 창은 음원을 직접 만지지 않는다)
    fn front_send(&mut self, to: shell::midifront::BtnTarget, mask: u32) {
        match to {
            shell::midifront::BtnTarget::Gs => self.m.dev.midi_buttons(mask),
            shell::midifront::BtnTarget::Mt32 => self.m.dev.midi_mt32_buttons(mask),
        };
    }

    /// MIDI 기계 틀 값(음량·좌우 등)을 설정에 담아 저장한다 — MIDI 믹서·MIDI 전면창(GAIN 손잡이)이 닫을 때 바꾼 것이 있으면.
    /// 넘겨받은 USB 면 쓰기를 걸어만 두고 돌아온다 (MSX·소리 안 멈춤). 결과 글
    fn midi_save(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usb: Option<&mut io_boot::Storage>,
        pers: &mut usbmenu::Persist,
    ) -> &'static str {
        if let Some(b) = self.m.dev.ext.synth.midibus.as_deref() {
            self.cur.midi.store(b, self.cur.sc55_set.unwrap_or(0));
        }
        self.audio.mixer.store(&mut self.cur);
        // 전면창에서 음원을 잠깐 바꿔 쓰는 중이면 파일에는 MSX 쪽 MIDI 설정이 나간다 (2026-12-28). 그 사이 바꾼 음량은 되돌릴 때 설정에 옮겨져 자동 저장됨
        self.front_swap();
        let r = match usb {
            Some(st) => self.save_from_window(t, tsc_hz, st, pers),
            None => match self.link.fwv.as_deref_mut() {
                Some(f) => {
                    blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                        pers.save_settings(f, tsc_hz, &mut [], &self.cur)
                    })
                }
                None => tr(S::SaveFailNoUsb),
            },
        };
        self.front_swap();
        r
    }
    /// 창에서 한 "설정 저장" (넘겨받은 USB). 쓰기를 걸어만 두고 돌아와 MSX 와 소리가 멈추지 않는다 (실기에서 설정 파일 쓰기 0.2 초).
    /// 걸었으면 빈 글(결과는 [`App::save_done`]), 못 걸었거나 기다려야 하는 드문 경우는 결과 글
    fn save_from_window(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        st: &mut io_boot::Storage,
        pers: &mut usbmenu::Persist,
    ) -> &'static str {
        // 걸린 하드·플로피·앞의 설정 쓰기를 먼저 끝낸다 (없으면 바로 지나감). 오래 걸렸으면 멈춘 시간으로 적는다
        let b0 = hal::time::tsc();
        usbmenu::finish_all(
            st,
            &mut self.m.dev.media.fdc.drv,
            self.link.hard.as_mut(),
            self.link.disk_sync.as_mut(),
            tsc_hz,
        );
        let now = hal::time::tsc();
        if now - b0 > self.pace.frame_tsc {
            self.pace.target = now;
            self.pace.paused += now - b0;
            self.perf.resume(now);
        }
        if pers.can_post() {
            return match pers.save_settings_post(st, &self.cur) {
                None => tr(S::SaveFailTooBig),
                Some(Err(r)) => r.text(),
                Some(Ok(())) => "",
            };
        }
        match hal::uefi::alloc_pages(t, io_boot::CH, false) {
            Some(scratch) => self.blocking(|a| pers.save_settings(st, tsc_hz, scratch, &a.cur)),
            None => tr(S::SaveFailMemory),
        }
    }

    /// 걸어 둔 설정 저장이 창이 떠 있는 동안 끝났으면 결과 글 (실패는 알림 띠에도)
    fn save_done() -> Option<&'static str> {
        let r = usbmenu::SaveRes::of_status(shell::doneroute::set_take()?);
        r.report(shell::wnote::What::Settings, settings::PATH);
        Some(r.text())
    }

    /// 믹서 창 열기: F10 목록 상자를 지우고 MSX 화면을 다시 올린다
    /// MIDI 전면창 위에 믹서(`PropsMix`) 또는 MIDI 믹서(`MidiMix`)를 띄운다. 전면창 그림은 뒤에 적어 두어 그대로 보이고(MSX 화면이 덮으면 되돌림),
    /// 파일 연주는 프레임마다 그대로 돈다. 같은 단축키·Esc 로 닫으면 돌아오고, 그 사이 다른 메뉴 단축키는 받지 않는다 (마스터님 2026-12-13)
    #[allow(clippy::too_many_arguments)]
    fn front_mixer<P: shell::screen::Par>(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        par: &P,
        ui: &mut UiLoc<'_, '_, '_>,
        ur: &mut UiRunVals,
        fw: &mut shell::midifront::FrontWin<'static>,
        a: Act,
    ) {
        self.front_behind(t, fw, ur.sc);
        if a == Act::PropsMix {
            let mut mx = self.mixer_open(t, false);
            while !mx.done {
                self.mixer_step(t, tsc_hz, &mut *ui.pers, &mut ur.mk, ui.live.usbio.as_mut(), ur.sc, &mut mx);
                if let Some(h) = ur.mk.hot_act.take() {
                    mx.done |= h == a; // 같은 단축키 = 닫기, 다른 단축키는 버림
                }
                self.live_wait_mk(&mut ui.live, &mut ur.mk);
            }
        } else {
            let mut mmr = self.midimix_open(t, par, &mut *ui.midi_mix);
            while !mmr.done {
                self.midimix_step(
                    t,
                    tsc_hz,
                    &mut *ui.pers,
                    &mut ur.mk,
                    ui.live.usbio.as_mut(),
                    ur.sc,
                    &mut *ui.midi_mix,
                    &mut mmr,
                );
                if let Some(h) = ur.mk.hot_act.take() {
                    mmr.done |= h == a;
                }
                self.live_wait_mk(&mut ui.live, &mut ur.mk);
            }
        }
        self.disp.behind_off();
        fw.home(); // 믹서에서 돌아와도 커서는 음량 다이얼
        self.win_open(t); // MSX 화면을 다시 깔고 전면창을 처음부터 그림
    }

    /// 전면창을 뒤 버퍼에 그리고 그 자리 그림을 적어 둔다 (위에 뜬 창이 열린 동안 MSX 화면이 덮으면 되돌림 — 메뉴 옆 창과 같은 길)
    fn front_behind(&mut self, t: &BspToken, fw: &mut shell::midifront::FrontWin<'static>, sc: u32) {
        let (w, h) = (self.disp.mn.w, self.disp.mn.h);
        let r = {
            let mut cv = overlay::Canvas {
                buf: &mut self.disp.back[..(w * h) as usize],
                w,
                h,
                bgr: self.disp.scr.bgr,
            };
            let (x, y, rw, rh) = fw.draw(&mut cv, &font::SMALL, sc); // (왼쪽, 위, 폭, 높이)
            (x, y, x + rw, y + rh)
        };
        let (x1, y1) = (r.2.min(w), r.3.min(h));
        let cap = (w * h / 2) as usize;
        if x1 <= r.0 || y1 <= r.1 || ((x1 - r.0) * (y1 - r.1)) as usize > cap {
            return;
        }
        if self.disp.behind_buf.is_none() {
            self.disp.behind_buf = filled_slice(t, cap, 0u32);
        }
        let Some(buf) = self.disp.behind_buf.as_deref_mut() else {
            return;
        };
        let rw = (x1 - r.0) as usize;
        let mut off = 0usize;
        for y in r.1..y1 {
            let src = (y * w + r.0) as usize;
            buf[off..off + rw].copy_from_slice(&self.disp.back[src..src + rw]);
            off += rw;
        }
        let mut b = Behind {
            rects: [(0, 0, 0, 0); 8],
            n: 1,
        };
        b.rects[0] = (r.0, r.1, x1, y1);
        self.disp.behind = Some(b);
        // 믹서는 바탕을 칠하지 않는 팝업으로 화면 가운데 (전면창과 조금 겹쳐도 됨 — 마스터님 2026-12-13)
        shell::browse_ui::popup_anchor(Some((shell::browse_ui::POP_CENTER, 0)));
        self.disp.blit_all(t);
    }

    /// `detail` = "세부 믹서…" 단추를 둠 (MIDI 전면창 위에서는 다른 창을 열 수 없어 뺌)
    fn mixer_open(&mut self, t: &BspToken, detail: bool) -> MixRun {
        let mut win = shell::mixwin::MixerWin::new(|c| self.m.dev.ch_present(c));
        if detail {
            win = win.with_detail();
        }
        self.win_open(t);
        self.disp.live_dirty = None;
        MixRun {
            win,
            status: "",
            redraw: true,
            done: false,
            fed: u64::MAX,
        }
    }
    /// 믹서 창의 한 프레임: 바꾸면 곧바로 기계·출력에 넣는다(닫은 뒤 첫 프레임부터 들림). 계기는 기계가 계속 돌므로 프레임마다 값을 넣는다(§8-25) —
    /// 마스터 = 합 소리 최대 진폭 × 마스터 음량 / 100 (9.0.23). "설정 저장" = 지금 설정 통째로(옵트인, 넘겨받은 USB 에만). 닫히면 `run.done`
    #[allow(clippy::too_many_arguments)]
    fn mixer_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        pers: &mut usbmenu::Persist,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut MixRun,
    ) {
        mk.topic = shell::scrhelp::MIXER;
        if let Some(msg) = Self::save_done() {
            run.status = msg;
            run.redraw = true;
        }
        let tick = self.m.frame.wrapping_add(self.midi.held_frames);
        if tick != run.fed {
            run.fed = tick;
            let peak = self.m.dev.sound.audio[..self.m.dev.sound.audio_n]
                .iter()
                .map(|&s| u32::from(s.unsigned_abs()))
                .max()
                .unwrap_or(0);
            run.win.feed(
                &self.m.dev.sound.lvl.0,
                peak * u32::from(self.audio.mixer.master) / 100,
            );
            run.redraw = true;
        }
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            let ptr =
                self.menu
                    .wptr
                    .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
            self.disp.paint(t, ptr, |cv| {
                run.win
                    .draw(cv, &font::SMALL, sc, &self.audio.mixer, run.status)
            });
        }
        let (keys, nk) = mk.poll(t, usb.as_deref_mut());
        let mp = self.win_ptr(); // 마우스 (9.0.23 믹서 `hc_mix`): 키 다음에 같은 길로 처리
        for src in keys
            .iter()
            .take(nk)
            .flatten()
            .map(|&k| Some(k))
            .chain(core::iter::once(None))
        {
            let ev = match (src, mp) {
                (Some(k), _) => run.win.key(k, &mut self.audio.mixer),
                (None, Some(p)) => run.win.mouse(&p, &mut self.audio.mixer),
                (None, None) => break,
            };
            run.redraw = true;
            match ev {
                shell::mixwin::MixEvent::Changed => {
                    // 9.0.23 `mix_apply` 교차: FM Towns 가 켜져 있는데 PCM 끔이 풀리면 FM Towns 를 끔(`snd_fmt_set(1)` — 설정도 끔 `SwFMTowns`).
                    // PCM 줄은 PCM 이 있는 기계에만 보이므로(9.0.23 `snd_present(MIX_PCM)`) 끔이 풀렸다는 것은 PCM 이 있다는 뜻
                    if self.m.dev.ext.fmd.is_some() && !self.audio.mixer.mute[Ch::Pcm as usize] {
                        self.cs.specials.fm_spare = msx::disable_fmtown(&mut self.m);
                        self.cur.fm_towns = Some(1);
                    }
                    apply_mix(&mut self.m.dev, &self.audio.mixer);
                    run.status = tr(S::Changed);
                }
                shell::mixwin::MixEvent::Save => {
                    self.front_swap(); // 전면창에서 잠깐 바꿔 쓴 음원은 파일에 안 나가게 (쓰는 동안만 MSX 쪽 설정으로)
                    run.status = match usb.as_deref_mut() {
                        Some(st) => {
                            self.audio.mixer.store(&mut self.cur);
                            self.save_from_window(t, tsc_hz, st, pers)
                        }
                        None => match self.link.fwv.as_deref_mut() {
                            // 펌웨어 길: 부팅 볼륨에 펌웨어 파일 쓰기로 (옵트인 없이 기본)
                            Some(f) => {
                                blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                                    self.audio.mixer.store(&mut self.cur);
                                    pers.save_settings(f, tsc_hz, &mut [], &self.cur)
                                })
                            }
                            None => tr(S::SaveFailNoUsb),
                        },
                    };
                    self.front_swap();
                }
                shell::mixwin::MixEvent::Close => run.done = true,
                shell::mixwin::MixEvent::Detail => {
                    // 단축키를 누른 것처럼 넘김: 세부 믹서를 닫으면 이 창으로 돌아옴
                    run.done = true;
                    mk.hot_act = Some(Act::LineMix);
                }
                shell::mixwin::MixEvent::None => {}
            }
        }
    }
    /// 세부 믹서 열기: 화면 아래 팝업, MSX 는 계속 돈다
    fn linemix_open(&mut self, t: &BspToken) -> LmRun {
        self.win_open(t);
        self.disp.live_dirty = None;
        LmRun {
            win: shell::linemix::LineMixWin::new(),
            done: false,
            fed: u64::MAX,
        }
    }
    /// 세부 믹서의 줄 값(이름·음·음량, `wave` 면 파형·계기도)을 기계에서 창으로
    fn linemix_feed(&mut self, win: &mut shell::linemix::LineMixWin, wave: bool) {
        use msx::linemix::{LineChip, MAX_CHIPS, WAVE};
        let mut chips = [LineChip::Psg; MAX_CHIPS];
        let n = self.m.dev.line_chips(&mut chips);
        win.set_chips(&chips[..n], |c| self.m.dev.line_rows(c));
        let Some(c) = win.chip() else { return };
        self.m.dev.line_watch(Some(c));
        for r in 0..win.rows() {
            let info = self.m.dev.line_info(c, r);
            if wave {
                let mut w = [0i16; WAVE];
                let peak = self.m.dev.line_read(c, r, &mut w);
                win.feed(r, info, &w, peak);
            } else {
                win.set_info(r, info);
            }
        }
    }
    /// 세부 믹서의 한 프레임: 키·마우스를 기계에 바로 넣고, 바뀐 타일만 다시 그림. 닫히면 `run.done`
    fn linemix_step(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut LmRun,
    ) {
        mk.topic = shell::scrhelp::LINE_MIX;
        use shell::linemix::Ev;
        let mut content = false;
        let tick = self.m.frame.wrapping_add(self.midi.held_frames) / 2;
        if tick != run.fed {
            run.fed = tick;
            self.linemix_feed(&mut run.win, true);
            content = true;
        }
        let mouse = self.win_ptr().map(|p| run.win.mouse(&p));
        let mut next = mouse;
        loop {
            let ev = match next.take() {
                Some(e) => e,
                None => match mk.poll_raw(t, usb.as_deref_mut()) {
                    Some(code) => {
                        content = true;
                        // 창 키는 `poll_raw` 로 받으므로 Shift 는 단축키 거르개의 수식 키 상태로 (01 왼쪽 · 02 오른쪽)
                        run.win.key_with(code, mk.hot_mods() & 0x03 != 0)
                    }
                    None => break,
                },
            };
            match ev {
                Ev::Op(c, r, op) => {
                    self.m.dev.line_op(c, r, op);
                    self.cur.linemix = *self.m.dev.line_cfg(); // 자동 저장에 함께 (혼자 듣기는 안 남음)
                    self.linemix_feed(&mut run.win, false);
                    content = true;
                }
                Ev::Chip => {
                    self.linemix_feed(&mut run.win, false);
                    content = true;
                }
                Ev::Close => run.done = true,
                Ev::None => {}
            }
        }
        content |= mouse.is_some();
        if core::mem::take(&mut self.disp.live_redraw) || content {
            let ptr = self.ptr_draw(sc);
            self.disp.paint_tiles(t, ptr, content, |cv| run.win.draw(cv));
        }
    }
    /// 입력 장치 창 열기 (9.0.23 속성 창 조이스틱·마우스 탭): 화면을 올리고 상태를 만든다
    fn input_open(&mut self, t: &BspToken) -> InputRun {
        self.win_open(t);
        self.disp.live_dirty = None;
        let _ = self.hid.inp.probe(0, self.hid.kb.key_down()); // 창을 열기 전에 쌓인 움직임은 버림
        InputRun {
            // 부팅 때 줄여 둔 그림 — 그 뒤 화면 크기가 바뀌었으면 간단한 그림으로
            art: if self.in_key == (self.disp.mn.w, self.disp.mn.h) { self.in_art } else { Default::default() },
            win: shell::inputwin::InputWin::new(),
            pad: self.hid.inp.env().pad,
            redraw: true,
            done: false,
        }
    }
    /// 입력 장치 창의 한 프레임: 조이스틱 포트·키, 마우스·터치패드 설정을 바로 씀(저장은 `sync_cur` 가). 키보드 조이스틱 키는 Enter 로 고른 뒤 누르는
    /// PC 키로 바꿈(`cap`). 시험 칸이 바뀐 프레임에는 그 칸만 다시 그린다. 닫히면 `run.done`
    fn input_step(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut InputRun,
    ) {
        mk.topic = shell::scrhelp::INPUT;
        // 포인터: 왼쪽 단추 = 탭 바꾸기. 오른쪽 단추 = 닫기 — 마우스 시험 중인 탭에서는 닫지 않음
        let before = self.disp.live_redraw;
        let ptr = self.win_ptr();
        let moved = ptr.is_some_and(|p| p.moved);
        if moved && !before {
            self.disp.live_redraw = false; // 포인터만 움직임: 창을 통째로 다시 그리지 않고 아래에서
        }
        if let Some(p) = ptr {
            if p.press & 1 != 0 && run.win.click(p.x, p.y) {
                run.redraw = true;
            } else if p.press & 2 != 0 && run.win.tab == shell::inputwin::TAB_JOY {
                mk.esc = true;
            }
        }
        // 패드를 시험하는 동안 Start 가 메뉴를 열지 않게
        self.menu.pad_start = false;
        let port = run.win.shown_port(&self.hid.inp.st);
        let probe = self.hid.inp.probe(port, self.hid.kb.key_down());
        let now = (hal::time::tsc() / (self.disp.toast.tsc_hz / 1000).max(1)) as u32;
        let test = run.win.tick(&self.hid.inp.st, probe, now);
        let env = self.hid.inp.env();
        if env.pad != run.pad {
            // 패드를 꽂거나 뺐다: 연결 글이 있는 곳까지 다시 그림
            run.pad = env.pad;
            run.redraw = true;
        }
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            let at = self.ptr_draw(sc);
            let env = shell::inputwin::Env {
                store: self.in_store,
                art: run.art,
                ..env
            };
            self.disp.paint(t, at, |cv| {
                run.win.draw(cv, &font::SMALL, sc, &self.hid.inp.st, &env)
            });
        } else if test || moved {
            let at = self.ptr_draw(sc);
            let mut cv = overlay::Canvas {
                buf: &mut self.disp.back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                w: self.disp.mn.w,
                h: self.disp.mn.h,
                bgr: self.disp.scr.bgr,
            };
            let env = shell::inputwin::Env {
                store: self.in_store,
                art: run.art,
                ..env
            };
            match run.win.draw_test(&mut cv, &self.hid.inp.st, &env) {
                Some(r) => self.disp.blit_popup(t, r, at),
                None => run.redraw = true,
            }
        }
        mk.hot_mode(if run.win.cap.is_some() {
            shell::keys::HotMode::Off
        } else {
            shell::keys::HotMode::All
        }); // 조이스틱 키를 잡는 동안은 단축키도 그 키로
        if run.win.cap.is_some() {
            if let Some(code) = mk.poll_raw(t, usb.as_deref_mut()) {
                run.redraw = true;
                let _ = run.win.capture(&mut self.hid.inp.st, code);
            }
        } else {
            let (keys, nk) = mk.poll(t, usb);
            for k in keys.iter().take(nk).flatten() {
                run.redraw = true;
                match run.win.key(*k, &mut self.hid.inp.st) {
                    shell::inputwin::InEvent::Changed => self.hid.inp.st.set.reset_prefs(),
                    shell::inputwin::InEvent::Close => run.done = true,
                    shell::inputwin::InEvent::None => {}
                }
            }
        }
    }
    /// 카메라 창 열기: 카메라를 켜 달라고 하고 상태를 만든다 (닫을 때 `camera_close` 로 꼭 끈다)
    fn camera_open(&mut self, t: &BspToken) -> CamRun {
        self.win_open(t);
        self.disp.live_dirty = None;
        let look = shell::camwin::look_of(
            self.cur.cam_mirror,
            self.cur.cam_bright,
            self.cur.cam_contrast,
        );
        io_boot::camera::set_look(look);
        io_boot::camera::want(true);
        CamRun {
            win: shell::camwin::CamWin::new(look),
            live: shell::camwin::Live::default(),
            seq: 0,
            redraw: true,
            done: false,
        }
    }
    /// 창의 값을 설정에 남긴다 (MSX 쪽 디지타이저도 이 값을 씀)
    fn camera_keep(&mut self, run: &CamRun) {
        let l = run.win.look;
        self.cur.cam_mirror = Some(l.mirror);
        self.cur.cam_bright = Some(l.bright);
        self.cur.cam_contrast = Some(l.contrast);
    }
    /// 카메라 창 닫기: 창이 부른 카메라를 끄고 바꾼 값을 설정에 남긴다
    fn camera_close(&mut self, run: &CamRun) {
        io_boot::camera::want(false);
        self.camera_keep(run);
        shell::damage::touched(self.disp.back); // 그림 자리는 창 그리기가 모르게 얹었다
    }
    /// 카메라 창의 한 프레임: 새 장이 왔으면 그림 자리만, 상태·설정이 바뀌었으면 창을 다시 그린다. 닫히면 `run.done`
    fn camera_step(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        usb: Option<&mut io_boot::Storage>,
        sc: u32,
        run: &mut CamRun,
    ) {
        mk.topic = shell::scrhelp::CAMERA;
        use shell::camwin::{CamEvent, CamState, Live};
        let before = self.disp.live_redraw;
        let ptr = self.win_ptr();
        let moved = ptr.is_some_and(|p| p.moved);
        if moved && !before {
            self.disp.live_redraw = false; // 포인터만 움직임: 창을 통째로 다시 그리지 않고 아래에서
        }
        if let Some(p) = ptr {
            if p.press & 1 != 0 {
                if run.win.click(p.x, p.y) == CamEvent::Changed {
                    io_boot::camera::set_look(run.win.look);
                }
                run.redraw = true;
            } else if p.press & 2 != 0 {
                mk.esc = true;
            }
        }
        let seq = io_boot::camera::seq();
        let live = Live {
            state: match io_boot::camera::state() {
                io_boot::camera::State::On if seq != 0 => CamState::On,
                io_boot::camera::State::Failed => CamState::Failed,
                _ => CamState::Starting,
            },
            fps: io_boot::camera::fps(),
        };
        if live != run.live {
            run.live = live;
            run.redraw = true;
        }
        let on = live.state == CamState::On;
        let mut fresh = seq != run.seq;
        run.seq = seq;
        if run.redraw || core::mem::take(&mut self.disp.live_redraw) {
            run.redraw = false;
            fresh = true;
            let at = self.ptr_draw(sc);
            let win = &mut run.win;
            self.disp.paint(t, at, |cv| {
                let r = win.draw(cv, &font::SMALL, sc, live);
                if on {
                    io_boot::camera::read(|px| {
                        let _ = win.video(cv, px);
                    });
                }
                r
            });
        }
        if on && (fresh || moved) {
            let at = self.ptr_draw(sc);
            let mut cv = overlay::Canvas {
                buf: &mut self.disp.back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                w: self.disp.mn.w,
                h: self.disp.mn.h,
                bgr: self.disp.scr.bgr,
            };
            let mut r = None;
            io_boot::camera::read(|px| r = run.win.video(&mut cv, px));
            if let Some(r) = r {
                self.disp.blit_popup(t, r, at);
            }
        } else if moved {
            run.redraw = true;
        }
        mk.hot_mode(shell::keys::HotMode::All);
        let (keys, nk) = mk.poll(t, usb);
        for k in keys.iter().take(nk).flatten() {
            run.redraw = true;
            match run.win.key(*k) {
                CamEvent::Changed => io_boot::camera::set_look(run.win.look),
                CamEvent::Close => run.done = true,
                CamEvent::None => {}
            }
        }
        self.camera_keep(run);
    }
    /// 확인·고르기 창의 한 프레임: 다시 그릴 일이 있으면 그리고 PC 키를 날것으로 받아 창에 넘긴다. 돌려주는 값이 `STAY` 가 아니면 끝난 것 (부르는 쪽이 이어서 `live_wait`)
    fn win_step_raw<V: LiveRawView>(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        mut usb: Option<&mut io_boot::Storage>,
        view: &mut V,
        sc: u32,
        redraw: &mut bool,
    ) -> V::Ev {
        if *redraw || core::mem::take(&mut self.disp.live_redraw) {
            *redraw = false;
            let ptr = self.ptr_draw(sc);
            self.disp.paint(t, ptr, |cv| view.draw(cv, sc));
        }
        let mut ev = V::STAY;
        if self.win_rclick() {
            mk.esc = true; // 오른쪽 단추 = 닫기 (Esc)
        }
        while let Some(code) = mk.poll_raw(t, usb.as_deref_mut()) {
            let before = view.sel();
            ev = view.key(code);
            *redraw |= view.sel() != before;
            if ev != V::STAY {
                break;
            }
        }
        ev
    }
    /// 창을 열 때: MSX 화면을 다시 올려 창이 그 위에 그려지게 한다
    /// 창 위 PC 포인터 한 번 (9.0.23 `mouse_frame` 의 창 쪽, 메뉴 막대와 같은 자리·민감도·휠 줄 수). 마우스가 없거나 꺼져 있으면 `None`.
    /// 움직이거나 누르면 포인터가 보이기 시작한다(`menu.wptr`). 움직임·눌림·휠이 없는 프레임도 `None`
    fn win_ptr(&mut self) -> Option<shell::toolwin::Ptr> {
        let on = self.hid.inp.st.set.count() > 0
            && self.hid.inp.st.mcfg.on
            && self.cur.mouse_menu != Some(false);
        let (dx, dy, dz, b) = self.hid.inp.take_ptr();
        let press = b & !self.menu.ptr_btn;
        self.menu.ptr_btn = b;
        // 마우스·터치패드가 없거나 껐으면 창의 포인터도 지운다 (지우려면 다시 그려야 함)
        if (!on || !self.hid.inp.ptr_seen) && core::mem::take(&mut self.menu.wptr) {
            self.disp.live_redraw = true;
        }
        if !on {
            return None;
        }
        let moved = dx != 0 || dy != 0;
        if moved {
            self.disp.live_redraw = true; // 마우스를 받지 않는 창도 포인터는 따라 움직이게
            let (sens, sc) = (
                self.hid.inp.st.mcfg.sens,
                ((self.disp.mn.h / 540).max(1)) as i32,
            );
            self.menu.ptr_x =
                (self.menu.ptr_x + dx * sens * sc / 100).clamp(0, self.disp.mn.w as i32 - 1);
            self.menu.ptr_y =
                (self.menu.ptr_y + dy * sens * sc / 100).clamp(0, self.disp.mn.h as i32 - 1);
        }
        if moved || press != 0 {
            self.menu.wptr = true;
        }
        if !(moved || press != 0 || dz != 0) {
            return None;
        }
        let wheel = (dz * self.hid.inp.st.mcfg.wheel.max(1)).clamp(-15, 15);
        Some(shell::toolwin::Ptr {
            x: self.menu.ptr_x,
            y: self.menu.ptr_y,
            moved,
            press,
            held: b & 1 != 0,
            wheel,
        })
    }
    /// 창과 함께 그릴 포인터 `(x, y, 배율)` — 마우스를 움직였거나 누른 뒤에만
    fn ptr_draw(&self, sc: u32) -> Option<(u32, u32, u32)> {
        self.menu
            .wptr
            .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc))
    }
    /// 마우스를 따로 받지 않는 창: 오른쪽 단추를 누르면 `true` (그 창에는 Esc 로 넘김)
    fn win_rclick(&mut self) -> bool {
        self.win_ptr().is_some_and(|p| p.press & 2 != 0)
    }

    fn win_open(&mut self, t: &BspToken) {
        self.menu.wptr = false;
        self.disp.ptr_shown = None;
        self.menu.corner = (0, false); // 창이 닫힌 뒤 포인터가 구석에 있어도 바로 메뉴가 열리지 않게
        self.disp.pop_last = None;
        (self.disp.pop_tile, self.disp.pop_toast) = (None, None); // 바뀐 칸만 그리는 창도 처음엔 전부
        if self.disp.behind.is_some() {
            return; // 메뉴를 남긴 채 옆에 뜨는 창: 화면을 새로 깔지 않고 카드만 그 위에 (메뉴가 그대로 보임)
        }
        self.disp.scr.invalidate();
        present_clean!(self.disp.scr, self.disp.back, self.m);
        self.disp.blit_all(t);
    }
    /// 라이브 창의 한 프레임: 다시 그릴 일이 있으면 그리고(`redraw`), 키를 받아 창에 넘긴다. 닫아야 하면 true (부르는 쪽이 이어서 `live_wait` 로 기계를 한 프레임 돌림)
    fn win_step<V: LiveView>(
        &mut self,
        t: &BspToken,
        mk: &mut MenuKeys,
        usb: Option<&mut io_boot::Storage>,
        view: &mut V,
        sc: u32,
        redraw: &mut bool,
    ) -> bool {
        let content = core::mem::take(redraw);
        if core::mem::take(&mut self.disp.live_redraw) || content {
            let ptr = self.ptr_draw(sc);
            if view.tiles() {
                self.disp.paint_tiles(t, ptr, content, |cv| view.draw(cv, sc));
            } else {
                self.disp.paint(t, ptr, |cv| view.draw(cv, sc));
            }
        }
        let mut done = false;
        // 포인터는 한 프레임에 한 번만 읽는다 (`win_ptr` 가 눌림 변화를 가져가므로): 오른쪽 단추 = 닫기 (Esc), 왼쪽 단추 상태는 창(마우스를 쓰는 창만)에
        if self.win_ptr().is_some_and(|p| p.press & 2 != 0) {
            mk.esc = true;
        }
        if view.mouse(self.menu.ptr_x, self.menu.ptr_y, self.menu.wptr && self.menu.ptr_btn & 1 != 0) {
            *redraw = true;
        }
        let (keys, nk) = mk.poll(t, usb);
        for k in keys.iter().take(nk).flatten() {
            *redraw = true;
            done |= view.key(*k);
        }
        done
    }
    /// 한 프레임의 기계·소리·화면: 기계 한 프레임 → 프린터·MIDI 내보내기 → 소리 → 화면 합성·상태 아이콘·알림 띠 → 시간 맞춤 (옛 매크로 `frame_core!`).
    /// `live` 면 화면 위에 창이 떠 있어 바뀐 곳을 `disp.live_dirty` 에 모아 둘 뿐 바로 올리지 않는다. `usb` 는 넘겨받은 USB(`main_loop` 의 `usbio`, 창 안에서는 창이 쥔 것),
    /// `ext_back` 은 창이 쥐고 있는 뒤 버퍼(`None` 이면 `disp.back`).
    fn emu_frame(
        &mut self,
        env: &mut FrameEnv<'_>,
        live: bool,
        f0: u64,
        mut usb: Option<&mut io_boot::Storage>,
        ext_back: Option<&mut [u32]>,
    ) {
        self.midi_log_frame(); // 쿠션 깊이와 지난 프레임의 MIDI 합성 세는 값 (어느 고리든 — 전면창·창·일시 정지도)
        self.file_play_frame(); // 전면창 파일 연주: 이번 프레임 몫을 그 기기에 (프레임을 돌리기 전에)
        let back: &mut [u32] = match ext_back {
            Some(b) => b,
            None => &mut *self.disp.back,
        };
        let (t, tsc_hz, t_start, par, name, turbo_r) = (
            env.t,
            env.tsc_hz,
            env.t_start,
            env.par,
            env.name,
            env.turbo_r,
        );
        let ((len_a, len_b), special_a, gfx9000) = (env.len, env.special_a, env.gfx9000);
        let (midi_in, midi_in_port) = (self.cur.midi_in, self.cur.midi_in_port);
        let (perf, prof, midi_was_muted, rec_wav_f, rec_vid_f) = (
            &mut self.perf,
            &mut self.prof,
            &mut self.misc.midi_was_muted,
            &mut self.misc.rec_wav_f,
            &mut self.misc.rec_vid_f,
        );
        let ms = |tsc: u64| ((tsc - t_start) * 1000 / tsc_hz) as u32;
        let c0 = hal::time::tsc();
        perf.add(Sec::Input, c0 - f0);
        // 믹서는 이 고리가 가진다 (MSX 밖 기계, 마스터님 2026-12-12): MSX 는 프레임 끝에 채널 입력판(MSX 음원 / MIDI)만 채우고,
        // 섞기(`Sound::mix_down`)는 아래에서 프레임마다 이 고리가 부른다 — MSX 가 멈춰 있어도 MIDI 판은 섞여 나간다
        self.m.dev.sound.ext_mix = true;
        self.m.dev.set_line_cfg(&self.cur.linemix); // 저장한 세부 믹서 값 (같으면 바로 돌아옴)
        // 전면창이 MSX 를 멈춰 둔 동안(MSX 가 MIDI 를 내지 않을 때 연 전면창)도 일시 정지처럼 MIDI 만
        if self.misc.mode.paused() || self.midi.hold {
            // MIDI 기기·믹서는 MSX 와 따로 도는 기계 (마스터님 2026-12-12): MSX 가 멈춰도 MIDI 는 제 박자로 — 울리던 음이 이어지고 스피커로 나간다.
            // MSX 음원·CPU 는 그대로 멈춰 있다. 꽂힌 MIDI 기계가 없으면 예전처럼 소리 없음
            self.midi.held_frames += 1;
            if self.m.dev.ext.synth.midibus.as_deref().is_some_and(|b| b.n > 0) && self.audio.last_n > 0 {
                self.m.dev.midi_only_frame(self.audio.last_n);
                self.m.dev.sound.mix_down();
            } else {
                self.m.dev.sound.audio_n = 0;
            }
        } else {
            video_in_step(&mut self.m.dev.video.vdp, &mut self.misc.cam_until, &self.cur, tsc_hz);
            self.m.run_frame();
            // 바깥 장치(가상 하드 USB 읽기)가 아직이라 MSX 시계가 선 프레임 — 그 프레임은 MSX 가 만든 소리 표본이 모자라다 (아래에서 MIDI 로 메움)
            let ws = core::mem::take(&mut self.m.wait_spins);
            // 시험판: 그런 프레임을 적는다 (처음 60 번만)
            {
                self.m.wait_spins = 0;
            }
            self.m.dev.sound.mix_down();
            if ws > 0 {
                // MSX 가 USB 읽기를 기다려 모자란 표본은 MIDI 로 메운다 (MIDI 기기는 MSX 와 따로 도는 기계 — 울리던 음이 끊기지 않게)
                self.m.dev.midi_top_up(self.audio.last_n);
            } else {
                // 온전한 프레임의 표본 수만 기억 (메울 때·멈춘 동안 MIDI 만 낼 때의 기준)
                self.audio.last_n = self.m.dev.sound.audio_n;
            }
            // 이번 프레임 소리가 들릴 만큼 컸나 (위아래 폭 — 직류가 남아 있어도 조용하면 0). PSG·FM·SCC·MIDI 무엇이든
            {
                let snd = &self.m.dev.sound;
                let n = snd.audio_n;
                let span = |w: &[i32]| w.iter().max().copied().unwrap_or(0) - w.iter().min().copied().unwrap_or(0);
                if n > 0 && span(&snd.wide_l.0[..n]).max(span(&snd.wide_r.0[..n])) > LOUD_SPAN {
                    self.audio.loud_at = hal::time::tsc().max(1);
                }
            }
            // 소리 저장·영상 녹화 훅 (9.0.23 `fe_frame` 의 `rec_feed`·`vrec_audio`): 한 프레임 소리와 화면을 쌓는다. 가득 차면 메인 고리가 저장하고 끝냄.
            if self.rec.wav.is_some() || self.rec.vid.is_some() {
                let n = self.m.dev.sound.audio_n;
                // 슈퍼임포즈 중이면 녹화에도 카메라 영상을 화면과 같은 규칙으로 얹음 (카메라 장은 얹는 동안만 붙잡고, 압축은 놓은 뒤)
                let vdp = &self.m.dev.video.vdp;
                let disp_lines = self.disp.scr.disp_lines;
                let over = if io_boot::camera::state() == io_boot::camera::State::On && io_boot::camera::seq() != 0 {
                    vdp.superimpose()
                } else {
                    0
                };
                let mut cam = |rgb: &mut [u8], w: u32, h: u32| {
                    if over != 0 {
                        io_boot::camera::read(|px| {
                            msx_core::vidrec::overlay(vdp, disp_lines, over, false, w, h, rgb, px, (shell::camwin::SRC_W, shell::camwin::SRC_H));
                        });
                    }
                };
                let fl = self.rec.feed(
                    &self.m.dev.sound.audio[..n],
                    &self.m.dev.sound.out_l[..n],
                    &self.m.dev.sound.out_r[..n],
                    vdp,
                    disp_lines,
                    false,
                    &mut cam,
                    (&*back, self.disp.mn.w, self.disp.mn.h, self.disp.scr.bgr),
                );
                self.misc.rec_full.0 |= fl.audio;
                self.misc.rec_full.1 |= fl.video;
            }
        }
        // 프린터: 이번 프레임에 보낸 글자를 모은다(가득이면 버리고 센다)
        if self.m.dev.io.printer.on {
            self.prn.collect(&mut self.m.dev.io.printer, tsc_hz);
        }
        // MSX-MIDI: 이번 프레임에 보낸 바이트를 USB MIDI 장치로(부팅 USB 와 같은 컨트롤러에 있을 때), 장치가 보낸 바이트는 받기 큐로
        if self.m.dev.io.midi.on {
            // 9.0.23 `midi_byte_clocks`: 단자에 USB MIDI 기계가 꽂혀 있으면 실제 선로 속도 (진짜 장치가 이어졌는지는 보지 않음)
            self.m.dev.io.midi.real_speed = self
                .m
                .dev
                .ext
                .synth
                .midibus
                .as_deref()
                .is_some_and(|b| b.find(msx_core::mididev::MDK_USB).is_some());
            drain_uart(&mut self.audio, &mut self.m, &mut usb, Uart::MsxMidi);
        }
        drain_uart(&mut self.audio, &mut self.m, &mut usb, Uart::Sfg);
        drain_uart(&mut self.audio, &mut self.m, &mut usb, Uart::Mm);
        // 기계 틀이 있으면 위 바이트는 코어가 프레임 끝에 이미 음원에 넣었다 — 여기서는 세기만
        let fed = core::mem::take(&mut self.m.dev.ext.synth.uart_fed);
        if fed > 0 {
            self.audio.midi_sent += u64::from(fed);
            self.audio.midi_sent_at = hal::time::tsc().max(1);
        }
        // USB MIDI 장치가 보낸 바이트 → MIDI IN 단자 (9.0.23 `fe_frame`: `MidiIn` 이 켜져 있고 단자가 있을 때, 고른 단자 — 없으면 있는 첫 단자 — 로).
        // 꺼져 있는 동안 쌓인 바이트는 버린다(켤 때 한꺼번에 쏟아지지 않게)
        if let Some(u) = usb.as_mut() {
            let jacks = msx::midi_jacks(&self.m.dev);
            if midi_in == Some(true) && jacks != 0 {
                let mut port = midi_in_port.unwrap_or(0);
                if jacks >> port & 1 == 0 {
                    port = (0..3u8).find(|&p| jacks >> p & 1 != 0).unwrap_or(0);
                }
                let mut rb = [0u8; 256];
                let mut n = 0;
                while n < rb.len()
                    && let Some(v) = u.midi_recv()
                {
                    rb[n] = v;
                    n += 1;
                }
                if n > 0 {
                    self.audio.midi_got += self.m.dev.midi_in_to(port, &rb[..n]) as u64;
                }
            } else {
                while u.midi_recv().is_some() {}
            }
        }
        // 바깥 기계: 첫 USB 기계 큐 → USB MIDI 장치 (Note On 세기 = MIDI 채널 × 기계 음량), 녹음기 큐 → .mid 녹음기 (9.0.23 `midi_frame`)
        if let Some(bus) = self.m.dev.ext.synth.midibus.as_deref_mut() {
            let now_ms = (hal::time::tsc() / (tsc_hz / 1000).max(1)) as u32;
            // 9.0.23 `mix_apply`: 마스터를 막 끈 순간 `silence_all`(USB MIDI 기계가 있으면 16 채널 서스테인·모든 음·모든 소리 끄기), 끈 동안은 USB MIDI 세기 0
            if self.audio.mixer.master_mute
                && !*midi_was_muted
                && bus.find(msx_core::mididev::MDK_USB).is_some()
                && let Some(u) = usb.as_mut().filter(|u| u.has_midi())
            {
                u.midi_send(&shell::midicfg::silence_bytes());
            }
            *midi_was_muted = self.audio.mixer.master_mute;
            let uvol = if self.audio.mixer.master_mute {
                0
            } else {
                self.audio.mixer.ch_vol(Ch::Midi)
            };
            match usb.as_mut().filter(|u| u.has_midi()) {
                Some(u) => {
                    let mut send = |b: &[u8]| u.midi_send(b);
                    self.audio.midi_out.frame(
                        bus,
                        uvol,
                        Some(&mut send as &mut dyn FnMut(&[u8]) -> usize),
                        now_ms,
                    );
                }
                None => self.audio.midi_out.frame(bus, uvol, None, now_ms),
            }
        }
        let a0 = hal::time::tsc();
        perf.add(Sec::Core, a0 - c0);
        let dec = shell::prof::take_dec(); // 이번 프레임 안의 영상 해독 (시험판 — 제품판은 0)
        prof.add(Zone::Emu, (a0 - c0).saturating_sub(dec));
        prof.add(Zone::Dec, dec);
        // 소리 (9.0.23 fe_frame: msx_run_frame → play_audio → present)
        // USB 소리 장치 꽂힘·빠짐·고른 출력을 따라 소리 나는 장치를 바꿈 (원자 읽기 몇 개, 기다리지 않음)
        snd_follow(&mut self.sd, &mut self.audio.snd, self.cur.audio_out.unwrap_or(0));
        if let Some(h) = self.sd.dev.as_mut() {
            // 속도가 100 % 가 아니거나 최대·터보·디스크 읽기·인쇄(`free_run`, 앞 프레임 기준)면 소리는 내지 않는다
            // (9.0.23 `play_audio`: 속도 0·200 % 초과는 무음; 여기는 안전하게 100 % 가 아니면 무음)
            let on = self.pace.speed_pct == 100 && !self.pace.speed_max && !self.pace.turbo_hold && !self.pace.free_run;
            self.m.dev.sound.io_hold = !on; // 소리를 안 내는 동안 동작음의 밀린 몫을 쓰지 않음
            if self.audio.snd.gate(h, on) {
                // 메뉴·파일 읽기 등으로 일부러 멈췄다 돌아왔으면 모자람으로 세지 않는다 (지연이 늘지 않게)
                if self.audio.paused_seen != self.pace.paused {
                    self.audio.paused_seen = self.pace.paused;
                    self.audio.snd.after_pause();
                }
                // 시험판: 출력 링이 비는 순간(지직·끊김)을 앞 쓰기와의 간격과 함께 — 처음 40 번만
                // 스피커 보정은 내장 스피커(HDA 아날로그)로 나갈 때만 — USB·HDMI 스피커에는 걸지 않음
                self.audio.snd.speaker_fix = if h.kind() == shell::sndsel::Kind::Hda && !shell::audio::AudioOut::digital(h) { self.audio.mixer.spk } else { 0 };
                self.audio.snd.write_stereo(
                    h,
                    // 자르기 전 넓은 값 — 직류를 먼저 빼고 자른다
                    &self.m.dev.sound.wide_l.0[..self.m.dev.sound.audio_n],
                    &self.m.dev.sound.wide_r.0[..self.m.dev.sound.audio_n],
                    i32::from(self.audio.mixer.master),
                    self.audio.mixer.master_mute,
                );
                // 시험판: 10 초마다 소리가 링에서 기다린 양 (가장 작은·평균·가장 큰, ms)과 목표 지연, 그동안의 모자람·넘침 수 — "소리가 늦다" 를 숫자로
            }
        }
        let v0 = hal::time::tsc();
        perf.add(Sec::Audio, v0 - a0);
        prof.add(Zone::Snd, v0 - a0);
        let mut vs_wait = 0; // 화면 맞추기로 기다린 시간 (일한 시간이 아님)
        // 화면 그리기·올리기 (`'screen`, 들여쓰기는 그대로): 화면을 덮는 창이 떠 있으면 어차피 가려지므로 통째로 건너뜀 (영상 녹화 중에는 `disp_lines` 때문에 그대로)
        'screen: {
            if live && self.rec.vid.is_none() && shell::damage::covers(back) {
                self.disp.skipped = true;
                self.ov.hide();
                self.ovd = shell::ovbar::Drawn::new();
                if self.m.frame.is_multiple_of(8) {
                    self.disp.live_redraw = true; // 값이 바뀌는 창을 위해 가끔 (바뀐 것이 없으면 아무것도 안 그림)
                }
                break 'screen;
            }
            if core::mem::take(&mut self.disp.skipped) {
                self.disp.scr.invalidate(); // 건너뛰는 동안의 화면을 통째로 다시
            }
            // 카트리지 자체 화면(OPEN P4 = 15)이 켜져 있나: 켜져 있으면 MSX 그리기·원래 화질 겹치기·카메라 겹치기를 건너뛰고 카트리지 버퍼만 올림
            let (cart_active, cart_mode) = msx::cart_view(&self.m).map_or((false, false), |c| (c.active, c.mode));
            // 동영상 화질: 엔진에 겹쳐 그릴 크기(P4 = 16 으로 연 영상이 아니거나 겹칠 수 없는 화면이면 0)와 보정 여부를 알림
            let vid_scr = msx::mp4_video_scr(&self.m);
            let vid_v9 = matches!(vid_scr, Some(13 | 14)); // V9990 으로 내보내는 영상
            // 카트리지 자체 화면: 그 자체가 원래 화질이라 슈퍼임포즈로 치고, Q 는 전체 화면과 오감
            let vid_cart = cart_active && vid_scr == Some(msx_core::mmcart::CART_SCR);
            let vid_can = vid_cart
                || (self.disp.scr.v9_on == vid_v9
                    && !cart_mode // 자체 화면용으로 연 영상은 끝나 MSX 가 보일 때도 VDP 용 겹치기·검정 띠를 안 씀
                    && !self.disp.scr.cart_on
                    && self.disp.scr.vcomp == 0);
            // Q: 보통(처음 VDP 화면) → 슈퍼임포즈 → 노트북 화면 전체 → 보통 … 으로 돎. 영상 그림이 MSX 화면에 나와 있는 동안만 (그 밖에는 글자 Q), 영상을 닫으면 처음으로
            let out_box = (self.disp.scr.x0, self.disp.scr.y0, self.disp.scr.out_w, self.disp.scr.out_h);
            // V9990 영상이면 그 그림의 크기 (화면이 영상 그대로일 때만)
            let v9_size = vid_scr.filter(|_| vid_v9).and_then(|s| {
                shell::vidover::v9_geo(self.m.dev.video.v9.as_ref()?, s, out_box).map(|g| g.size())
            });
            self.hid.kb.full_key_on = vid_can
                && shell::screen::Par::lanes(par) > 1
                && (vid_cart || v9_size.is_some() || vid_scr.is_some_and(|s| shell::vidover::matches(&self.m.dev.video.vdp, s)))
                && msx::mp4_engine(&mut self.m).is_some_and(|e| e.can_overlay());
            let pressed = self.hid.kb.take_full_key();
            self.disp.vid_view = shell::vidover::next_view(
                self.disp.vid_view,
                vid_scr.is_some(),
                msx::mp4_superimpose(&self.m),
                vid_cart,
                pressed,
            );
            // Q 안내 카드: 영상을 처음 틀 때 한 번, 그 뒤로는 Q 로 보기가 바뀔 때마다. MSX 화면에서는 표시줄 위로 올림
            if vid_scr.is_none() {
                if core::mem::take(&mut self.disp.vid_hint) && self.disp.toast.video {
                    self.disp.toast.until = 0; // 영상을 닫았으면 안내도 바로 거둠
                }
            } else if pressed || (self.hid.kb.full_key_on && !self.disp.vid_hint) {
                self.disp.vid_hint = true;
                let view = self.disp.vid_view;
                let s = &self.disp.scr;
                let up = if view == shell::vidover::VIEW_FULL {
                    0
                } else if vid_v9 || vid_cart {
                    self.disp.mn.h.saturating_sub(s.y0 + s.out_h * 220 / 240)
                } else {
                    shell::vidover::bar_height(s.row_y(), s.voff, s.disp_lines, self.disp.mn.h)
                };
                self.disp.toast.video_view(view, vid_cart, up);
            }
            let vid_over = vid_can && self.disp.vid_view >= shell::vidover::VIEW_OVER;
            let vid_full = vid_can && self.disp.vid_view == shell::vidover::VIEW_FULL;
            let full_size = if vid_full { (self.disp.mn.w, self.disp.mn.h) } else { (0, 0) };
            {
                let s = &self.disp.scr;
                let (top, end) = (
                    s.row_y()[s.voff as usize],
                    s.row_y()[(s.voff + s.disp_lines) as usize],
                );
                let size = match v9_size {
                    _ if vid_cart => full_size, // 전체 화면일 때만 큰 그림
                    _ if !vid_over => (0, 0),
                    Some(z) => z,
                    None if vid_v9 => (0, 0),
                    None => (s.out_w, end - top),
                };
                let disp = s.disp_lines;
                let pic = (s.out_w, s.out_h);
                msx::mm_cart_target(&mut self.m, pic.0, pic.1); // 자체 화면 크기를 고르는 힌트 (다음 OPEN 때 씀)
                if let Some(e) = msx::mp4_engine(&mut self.m) {
                    e.set_overlay(size.0, size.1, disp);
                    e.set_full(full_size.0, full_size.1);
                    e.set_enhance(self.cur.vid_sharp != Some(false));
                }
            }
            // 영상 그림은 들리는 소리에 맞춤: 대기 중인 소리만큼 늦추되 그림이 화면에 늦게 나가는 약 한 프레임은 뺌
            msx::mp4_sound_lag(&mut self.m, (self.audio.snd.last_queue().max(0) as u32 / 48).saturating_sub(16));
            // 동영상이 보이는 동안 좌우 여백도 위·아래 띠와 같은 검정
            let video_black = cart_active
                || (vid_can && v9_size.is_some()) // V9990 으로 나오는 영상
                || (!self.disp.scr.v9_on
                    && !cart_mode
                    && self.disp.scr.vcomp == 0
                    && msx::mp4_video_scr(&self.m)
                        .is_some_and(|s| shell::vidover::matches(&self.m.dev.video.vdp, s)));
            self.disp.scr.set_black_border(video_black);
            // 슈퍼임포즈 (`SET VIDEO 2`·`3`): 카메라 장이 있을 때만 MSX 화면 뒤에 영상
            let vdp = &self.m.dev.video.vdp;
            let cam_seq = io_boot::camera::seq();
            let over = if !cart_active && io_boot::camera::state() == io_boot::camera::State::On && cam_seq != 0 {
                vdp.superimpose()
            } else {
                0
            };
            self.disp.scr.video_mode(over);
            // 전체 화면: MSX 는 안 그리고 영상만. 자리를 옮기는 사이처럼 그림이 잠깐 없으면 1 초까지 나가던 것을 그대로 둠
            let full_pic = msx::mp4_overlay(&self.m)
                .filter(|o| vid_full && over == 0 && o.full && (vid_cart || v9_size.is_some() || shell::vidover::matches(vdp, o.scr)));
            self.disp.full_hold = if full_pic.is_some() { 0 } else { self.disp.full_hold.saturating_add(1) };
            let full_now = vid_full
                && over == 0
                && (full_pic.is_some() || (self.disp.full_shown && self.disp.full_hold < 60));
            let mut full_rc = None;
            if full_now {
                // 알림·막대처럼 위에 그린 것이 있으면 새 그림이 없어도 다시 칠해 지움
                let on_top = live
                    || self.disp.toast.shown
                    || self.disp.wn_shown
                    || self.disp.tape_shown
                    || self.ov.on != 0;
                if let Some(o) = full_pic
                    && (on_top || self.disp.full_over || !self.disp.full_shown || self.disp.vid_seq != Some(o.seq))
                {
                    shell::damage::touched(back); // 뒤 버퍼의 창 위에 덮어 그림
                    let (w, h) = (self.disp.mn.w, self.disp.mn.h);
                    if shell::vidover::draw_full(back, w, h, self.disp.scr.bgr, &o) {
                        full_rc = Some((0, 0, w, h));
                    }
                    self.disp.vid_seq = Some(o.seq);
                }
                self.disp.full_over = on_top;
                self.disp.full_shown = true;
            } else if core::mem::take(&mut self.disp.full_shown) {
                self.disp.vid_seq = None;
                self.disp.scr.invalidate(); // MSX 화면과 여백을 통째로 다시
            }
            // 겹치던 영상이 끝났으면 MSX 화면을 그리기 앞에 통째로 다시 그리게 함 (덮었던 자국이 한 장이라도 남지 않게)
            if !full_now
                && self.disp.vid_seq.is_some()
                && !msx::mp4_overlay(&self.m)
                    .is_some_and(|o| vid_over && over == 0 && (v9_size.is_some() || shell::vidover::matches(vdp, o.scr)))
            {
                self.disp.vid_seq = None;
                self.disp.scr.invalidate();
            }
            let mut d = match msx::cart_view(&self.m).filter(|c| c.active) {
                _ if full_now => shell::screen::Dirty::default(),
                // 카트리지 자체 화면: MSX 를 그리지 않고 카트리지가 그린 영상만 올림 (바뀐 장일 때만)
                Some(c) => self.disp.scr.present_cart(back, vdp, &c, par),
                None => {
                    self.disp.scr.set_cart(false); // 끝·STOP·리셋: MSX 화면을 통째로 다시
                    self.disp.scr.present_with(back, vdp, self.m.dev.video.v9.as_ref(), par)
                }
            };
            if over != 0 {
                // 일꾼 코어가 없으면 두 장에 한 번만 화면 전체에 (30 → 15 장)
                let step = if shell::screen::Par::lanes(par) > 1 {
                    1
                } else {
                    2
                };
                let fresh = cam_seq.wrapping_sub(self.misc.cam_shown) >= step;
                if fresh {
                    self.misc.cam_shown = cam_seq;
                }
                let size = (shell::camwin::SRC_W, shell::camwin::SRC_H);
                io_boot::camera::read(|px| {
                    d = self.disp.scr.superimpose(back, vdp, px, size, fresh, d, par);
                });
            }
            // 화면 점검 (시험판): 올린 120 장에 한 번, 바뀐 줄만 그린 그림이 처음부터 그린 것과 같은지
            // 동영상 겹쳐 그리기: 영상이 써 넣은 점에만 원래 화질 그림을 덮음
            let shown = msx::mp4_overlay(&self.m)
                .filter(|o| vid_over && over == 0 && (v9_size.is_some() || shell::vidover::matches(vdp, o.scr)));
            let over_rc = match shown {
                _ if full_now => full_rc,
                Some(o) => {
                    let rows = if self.disp.vid_seq != Some(o.seq) || d.full {
                        (0, self.disp.mn.h)
                    } else if d.any() {
                        (d.y0, d.y1)
                    } else {
                        (0, 0)
                    };
                    self.disp.vid_seq = Some(o.seq);
                    let s = &self.disp.scr;
                    let v9g = self.m.dev.video.v9.as_ref().filter(|_| s.v9_on).and_then(|v| shell::vidover::v9_geo(v, o.scr, out_box));
                    let geo = shell::vidover::Geo {
                        w: s.w,
                        x0: s.x0,
                        out_w: s.out_w,
                        row_y: s.row_y(),
                        voff: s.voff,
                        disp_lines: s.disp_lines,
                        bgr: s.bgr,
                    };
                    match v9g {
                        Some(g) => shell::vidover::draw_v9(back, s.w, s.bgr, &g, &o, rows),
                        None => shell::vidover::draw(back, &geo, vdp, &o, rows),
                    }
                }
                None => None,
            };
            let r = self.disp.scr.dirty_rect(&d); // 나란히(화면 소스)면 V9990 칸까지
            let r = match (r, over_rc) {
                (Some(a), Some(b)) => Some((a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))),
                (a, b) => a.or(b),
            };
            // 옆 패널 상태 아이콘 (UI-3, 9.0.23 `draw_panel`): 장치·소리 상태가 바뀌었거나 여백을 통째로 다시 칠했을 때만 그린다.
            let r = if full_now {
                r // 전체 화면 영상 위에는 안 그림 (되돌아가면 여백과 함께 다시 그림)
            } else {
                if self.rec.wav.is_some() {
                    rec_wav_f.get_or_insert(self.m.frame);
                } else {
                    *rec_wav_f = None;
                }
                if self.rec.vid.is_some() {
                    rec_vid_f.get_or_insert(self.m.frame);
                } else {
                    *rec_vid_f = None;
                }
                let mut si = shell::status::StatusIn {
                    now: ms(hal::time::tsc()),
                    ui: live || self.misc.mode.paused(),
                    ..Default::default()
                };
                si.caps = self.m.dev.io.ppi_c & 0x40 == 0; // PPI C 비트 6 = 0 이면 켜짐
                si.kana = self.m.dev.sound.psg.reg[15] & 0x80 == 0; // PSG 포트 B 비트 7
                si.hangul = !shell::status::machine_japanese(name);
                for k in 0..2 {
                    let n = if k == 0 { len_a } else { len_b };
                    si.media[k] = shell::status::Media {
                        present: n > 0,
                        busy: n > 0
                            && self.m.dev.media.fdc.motor
                            && self
                                .m
                                .cpu
                                .cycles
                                .get()
                                .wrapping_sub(self.m.dev.media.fdc.last_access[k])
                                < 3_579_545 / 6,
                    };
                }
                si.media[shell::status::mp::TAPE] = shell::status::Media {
                    present: self.m.dev.io.tape.loaded(),
                    busy: self.m.dev.io.tape.loaded() && self.m.dev.io.tape.motor(),
                };
                // 가상 하드 폴더(X86MSX VHD)도 하드: 하나라도 올라와 있으면 있는 것이고, 처리한 요청 수가 바뀌면 읽고 쓰는 중
                let vhd_up = self.m.dev.vhd_on() && (0..6).any(|i| self.m.dev.vhd_up(i));
                si.hd_ops = self.m.dev.media.vhd.calls;
                si.media[shell::status::mp::HD] = shell::status::Media {
                    present: vhd_up || self.link.hard.is_some() || self.link.bhd.is_some(),
                    busy: self.link.hard.as_ref().is_some_and(|h| h.busy)
                        || self.link.bhd.as_ref().is_some_and(|b| b.busy),
                };
                si.media[shell::status::mp::PRINTER] = shell::status::Media {
                    present: self.m.dev.io.printer.on,
                    busy: false,
                };
                for (i, c) in self.m.dev.slots.carts.iter().enumerate().take(8) {
                    si.carts[i] = c.is_some();
                }
                // 일반 롬 카트리지 게임 실행 중이면 아무것도 안 보임 (9.0.23 `status_rom_game`: 특수 카트리지가 아닌 것이 꽂힘)
                si.rom_game = (self.m.dev.slots.carts[0].is_some() && !special_a)
                    || (self.m.dev.slots.carts[1].is_some() && !gfx9000);
                for (i, c) in Ch::ALL.iter().enumerate() {
                    si.lvl[i] = self.m.dev.sound.lvl.0[i];
                    si.present[i] = shell::sndsw::present(&self.m.dev, *c);
                    si.mute[i] = self.audio.mixer.mute[i];
                }
                si.v9 = self.disp.scr.v9_on || self.disp.scr.vcomp == 3;
                si.rec = rec_wav_f.map(|f| ((self.m.frame - f) / 60) as u32);
                si.vrec = rec_vid_f.map(|f| ((self.m.frame - f) / 60) as u32);
                si.r800 = self.m.cpu.r800; // CPU·인터넷 칩 (D 묶음, 9.0.23 cpu_tick·fe_net.inc)
                si.turbo_r = turbo_r;
                si.net_on = msx::net_on_slot(&self.m.dev).is_some()
                    && self.net_icon.as_mut().is_some_and(|p| {
                        msx_core::netcard::NetHost::net_state(p) == msx_core::netcard::NET_UP
                    });
                si.net_act = self.m.dev.ext.net.card.act;
                let changed = self.disp.icons.tick(&si);
                let ep = self.disp.scr.margin_epoch();
                if changed || self.disp.icons.drawn_epoch != ep {
                    let redrawn = self.disp.icons.drawn_epoch != ep; // 여백을 통째로 다시 칠했다 — 지울 필요 없이 그리기만
                    let old = self.disp.icons.rects();
                    if !redrawn {
                        for rc in old.iter().flatten() {
                            self.disp.scr.paint_side(back, &self.m.dev.video.vdp, *rc);
                        }
                    }
                    let g = shell::status::Geo {
                        w: self.disp.mn.w,
                        h: self.disp.mn.h,
                        x0: self.disp.scr.x0,
                        out_w: self.disp.scr.out_w,
                        top: self.disp.scr.y0,
                        bottom: self.disp.scr.pic_bottom(),
                        sc: (self.disp.mn.h / 540).max(1),
                    };
                    let nw = {
                        let mut cv = overlay::Canvas {
                            buf: &mut back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                            w: self.disp.mn.w,
                            h: self.disp.mn.h,
                            bgr: self.disp.scr.bgr,
                        };
                        self.disp.icons.draw(&mut cv, &g, &font::SMALL, &si)
                    };
                    self.disp.icons.drawn_epoch = ep;
                    let mut r = r;
                    for rc in nw
                        .iter()
                        .flatten()
                        .chain(old.iter().flatten().filter(|_| !redrawn))
                    {
                        r = Some(r.map_or(*rc, |o| {
                            (o.0.min(rc.0), o.1.min(rc.1), o.2.max(rc.2), o.3.max(rc.3))
                        }));
                    }
                    r
                } else {
                    // 음원 칩 안 LED 계기만 (9.0.23 sndm_frame)
                    let mut cv = overlay::Canvas {
                        buf: &mut back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                        w: self.disp.mn.w,
                        h: self.disp.mn.h,
                        bgr: self.disp.scr.bgr,
                    };
                    match self.disp.icons.meters(&mut cv, &si) {
                        Some(rc) => Some(r.map_or(rc, |o: shell::status::Rect| {
                            (o.0.min(rc.0), o.1.min(rc.1), o.2.max(rc.2), o.3.max(rc.3))
                        })),
                        None => r,
                    }
                }
            };
            // 쓰기 실패 알림 띠 (`shell::wnote`): 무엇을 왜 못 썼는지 화면 아래에 몇 초. 사라지면 화면을 통째로 다시 그린다.
            let r = match shell::wnote::active(self.m.frame) {
                Some((what, why)) => {
                    let sc = (self.disp.mn.h / 540).max(1);
                    let mut msg = [0u8; 200];
                    let mut cw = Cursor { b: &mut msg, n: 0 };
                    let _ = shell::wnote::compose(&mut cw, what, why);
                    let nmsg = cw.n;
                    let text = core::str::from_utf8(&msg[..nmsg]).unwrap_or("");
                    let bh = (font::SMALL.height + 6) * sc;
                    let by = self.disp.mn.h.saturating_sub(bh);
                    let mut cv = overlay::Canvas {
                        buf: &mut back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                        w: self.disp.mn.w,
                        h: self.disp.mn.h,
                        bgr: self.disp.scr.bgr,
                    };
                    cv.fill_rect(0, by, self.disp.mn.w, bh, 0x00A0_2020);
                    cv.text_s(
                        &font::SMALL,
                        8 * sc,
                        by + 3 * sc,
                        overlay::fit(
                            &font::SMALL,
                            text,
                            self.disp.mn.w.saturating_sub(16 * sc) / sc,
                        ),
                        0x00FF_FFFF,
                        None,
                        sc,
                    );
                    self.disp.wn_shown = true;
                    Some(r.map_or((0, by, self.disp.mn.w, self.disp.mn.h), |o| {
                        (
                            0,
                            o.1.min(by),
                            o.2.max(self.disp.mn.w),
                            o.3.max(self.disp.mn.h),
                        )
                    }))
                }
                None => {
                    if core::mem::take(&mut self.disp.wn_shown) {
                        self.disp.scr.invalidate(); // 띠를 지우고 MSX 화면을 다시 그림 (다음 프레임에 통째로)
                    }
                    r
                }
            };
            // 테이프가 도는 동안(모터 켜짐) 화면 위쪽에 작은 카세트와 도는 릴 — 다 읽으면 사라지고 화면을 통째로 다시 그린다.
            let r = if !live && self.m.dev.io.tape.loaded() && self.m.dev.io.tape.motor() {
                let (pos_kb, size_kb) = (
                    (self.m.dev.io.tape.pos() / 1024) as u32,
                    (self.m.dev.io.tape.size() / 1024) as u32,
                );
                let p =
                    core::str::from_utf8(&self.cs.tape_name.0[..self.cs.tape_name.1]).unwrap_or("");
                let mut cv = overlay::Canvas {
                    buf: &mut back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                    w: self.disp.mn.w,
                    h: self.disp.mn.h,
                    bgr: self.disp.scr.bgr,
                };
                let rc = shell::tapewin::draw_running(
                    &mut cv,
                    shell::mediactl::split_path(p).1,
                    pos_kb,
                    size_kb,
                    u64::from(ms(hal::time::tsc())),
                );
                self.disp.tape_shown = true;
                Some(r.map_or(rc, |o| {
                    (o.0.min(rc.0), o.1.min(rc.1), o.2.max(rc.2), o.3.max(rc.3))
                }))
            } else {
                if core::mem::take(&mut self.disp.tape_shown) {
                    self.disp.scr.invalidate();
                }
                r
            };
            // 알림 띠(메뉴 동작 결과: 속도·음량·저장됨·리셋 …): 쓰기 실패 띠 위에 몇 초. 사라지면 화면을 통째로 다시 그린다.
            let r = if hal::time::tsc() < self.disp.toast.until {
                // 9.0.23 `draw_toasts`: 화면 아래 가운데 알림 카드 (남은 시간 막대 포함)
                let life = self.disp.toast.tsc_hz * 5 / 2;
                let left =
                    (self.disp.toast.until - hal::time::tsc()).min(life) * 1000 / life.max(1);
                let mut cv = overlay::Canvas {
                    buf: &mut back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                    w: self.disp.mn.w,
                    h: self.disp.mn.h,
                    bgr: self.disp.scr.bgr,
                };
                let rc = self.disp.toast.draw(&mut cv, left as u32);
                self.disp.toast.shown = true;
                if self.disp.toast.last.replace(rc).is_some_and(|old| old != rc) {
                    self.disp.scr.invalidate(); // 카드 자리·크기가 바뀜: 앞 카드의 자국을 다음 프레임에 지움
                }
                Some(r.map_or(rc, |o| {
                    (o.0.min(rc.0), o.1.min(rc.1), o.2.max(rc.2), o.3.max(rc.3))
                }))
            } else {
                self.disp.toast.last = None;
                if core::mem::take(&mut self.disp.toast.shown) {
                    self.disp.scr.invalidate();
                }
                r
            };
            // 떠 있는 도구 막대·미디어 판 (9.0.23 `fe_ov.inc`): 포인터를 위끝·오른쪽 끝으로 올리면 나타나고 떠나면 0.5 초 뒤 사라진다
            let r = {
                let (w, h) = (self.disp.mn.w, self.disp.mn.h);
                let sc = (h / 540).max(1);
                let (px, py) = (self.menu.ptr_x, self.menu.ptr_y);
                let now = ms(hal::time::tsc());
                let inside = self.ovd.contains(px, py);
                let pressed = self.menu.ptr_btn & 1 != 0 && self.ov_btn & 1 == 0;
                let rpressed = self.menu.ptr_btn & 2 != 0 && self.ov_btn & 2 == 0;
                self.ov_btn = self.menu.ptr_btn;
                let was_on = self.ov.on;
                if !live && OV_EDGE {
                    self.ov.update(now, (px, py), (w, h), sc, inside);
                } else {
                    self.ov.hide();
                }
                if pressed
                    && self.ov.on != 0
                    && let Some(hit) = self.ovd.at(px, py)
                {
                    use shell::ovbar::Hit;
                    match hit {
                        Hit::Mach => self.ov_act = Some(Act::MachineSel),
                        Hit::Save => self.ov_act = Some(Act::QuickSave),
                        Hit::Load => self.ov_act = Some(Act::QuickLoad),
                        Hit::Pause => self.ov_act = Some(Act::RunPause),
                        Hit::Shot => self.ov_act = Some(Act::Screenshot),
                        Hit::Speed(k) => {
                            self.ov_act = Some(
                                [Act::SpeedNormal, Act::Speed2x, Act::Speed4x, Act::SpeedMax]
                                    [usize::from(k & 3)],
                            )
                        }
                        Hit::Mix => self.ov_act = Some(Act::PropsMix),
                        Hit::Vol(p) => {
                            self.audio.mixer.master = p;
                            self.audio.mixer.master_mute = false;
                        }
                        Hit::Menu => self.ov_act = Some(Act::Menu),
                        Hit::Card(k) => {
                            self.ov_act = self
                                .ov_card
                                .get(k)
                                .map(|c| c.0)
                                .filter(|a| *a != Act::None)
                                .or(Some(Act::Menu))
                        }
                        Hit::Reset => self.ov_act = Some(Act::HardReset),
                        Hit::Power => self.ov_act = Some(Act::Exit),
                        Hit::Mon | Hit::Scan => {
                            // 9.0.23 `OB_MON`(컬러→흑백→녹색→호박색)·`OB_SCAN`(스캔라인 끄기 ↔ 마지막 세기): 속성 창 효과 탭과 같은 값을 바꿈
                            let mut v = self.disp.scr.video();
                            if hit == Hit::Mon {
                                v.monitor = (v.monitor + 1) & 3;
                            } else {
                                v.toggle_scanlines();
                            }
                            self.disp.scr.set_video(v);
                            self.cur.video = v.to_cfg(self.disp.icons.always);
                        }
                    }
                }
                if rpressed
                    && self.ov.on != 0
                    && let Some(shell::ovbar::Hit::Card(k)) = self.ovd.at(px, py)
                    && let Some(c) = self.ov_card.get(k)
                    && c.1 != Act::None
                {
                    self.ov_act = Some(c.1); // 9.0.23: 카드를 오른쪽 단추로 누르면 꺼내기
                }
                if self.ov.on != 0 {
                    let mut lab = [[0u8; 40]; 14];
                    let mut nm = [[0u8; 40]; 14];
                    let (mut labn, mut nmn) = ([0usize; 14], [0usize; 14]);
                    let mut kinds = [shell::ovbar::CardKind::Cart; 14];
                    let mut busy = [false; 14];
                    let mut tapev: [Option<(u32, u32)>; 14] = [None; 14];
                    let mut has = [false; 14];
                    let mut nc = 0usize;
                    let lang = shell::lang::get();
                    let sub = self.m.mem.subslotted;
                    for k in 0..8usize {
                        let present = self.m.dev.slots.carts.get(k).is_some_and(Option::is_some);
                        if k >= 2 && !present {
                            continue;
                        }
                        let at = self.m.dev.slots.cart_at.get(k).copied().flatten();
                        let is_sub = at.is_some_and(|(p, _)| sub.get(p).copied().unwrap_or(false));
                        labn[nc] = shell::menubar::slot_label(at, is_sub, lang, &mut lab[nc]);
                        let rom = self.cs.sram_rom[k];
                        if present && rom.1 > 0 {
                            nmn[nc] = base40(&rom.0[..rom.1], &mut nm[nc]);
                        } else if present {
                            nmn[nc] = 0;
                        }
                        has[nc] = present && rom.1 > 0;
                        kinds[nc] = shell::ovbar::CardKind::Cart;
                        self.ov_card[nc] = (Act::CartInsert(k as u8), Act::CartEject(k as u8));
                        nc += 1;
                    }
                    for (dk, (len, bytes)) in
                        [(len_a, &self.cs.pick_name), (len_b, &self.cs.pick_name_b)]
                            .into_iter()
                            .enumerate()
                    {
                        let drives = if self.m.dev.media.fdc_kind != 0 {
                            self.m.dev.media.fdc.ndrives.clamp(0, 2) as usize
                        } else {
                            0
                        };
                        if dk >= drives {
                            continue;
                        }
                        let t = tr(S::OvDrive).as_bytes();
                        lab[nc][..t.len().min(30)].copy_from_slice(&t[..t.len().min(30)]);
                        let mut n = t.len().min(30);
                        lab[nc][n] = b' ';
                        lab[nc][n + 1] = b'A' + dk as u8;
                        n += 2;
                        labn[nc] = n;
                        if len > 0 {
                            nmn[nc] = base40(&bytes[..len.min(io_svc::PATH_MAX)], &mut nm[nc]);
                            has[nc] = true;
                        }
                        busy[nc] = len > 0
                            && self.m.dev.media.fdc.motor
                            && self
                                .m
                                .cpu
                                .cycles
                                .get()
                                .wrapping_sub(self.m.dev.media.fdc.last_access[dk])
                                < 3_579_545 / 6;
                        kinds[nc] = shell::ovbar::CardKind::Disk;
                        self.ov_card[nc] = (Act::DiskInsert(dk as u8), Act::DiskEject(dk as u8));
                        nc += 1;
                    }
                    if !turbo_r {
                        let t = tr(S::MbCassette).as_bytes();
                        let n = t.len().min(38);
                        lab[nc][..n].copy_from_slice(&t[..n]);
                        labn[nc] = n;
                        let loaded = self.m.dev.io.tape.loaded();
                        if loaded {
                            let tn = self.cs.tape_name;
                            nmn[nc] = base40(&tn.0[..tn.1.min(io_svc::PATH_MAX)], &mut nm[nc]);
                            has[nc] = nmn[nc] > 0;
                            tapev[nc] = Some((
                                self.m.dev.io.tape.pos() as u32,
                                self.m.dev.io.tape.size() as u32,
                            ));
                        }
                        busy[nc] = loaded && self.m.dev.io.tape.motor();
                        kinds[nc] = shell::ovbar::CardKind::Tape;
                        self.ov_card[nc] = (Act::TapeInsert, Act::TapeEject);
                        nc += 1;
                    }
                    {
                        let t = tr(S::MbHarddisk).as_bytes();
                        let n = t.len().min(38);
                        lab[nc][..n].copy_from_slice(&t[..n]);
                        labn[nc] = n;
                        if self.link.hard.is_some() || self.link.bhd.is_some() {
                            let t = tr(S::MbHarddisk).as_bytes();
                            let n = t.len().min(38);
                            nm[nc][..n].copy_from_slice(&t[..n]);
                            nmn[nc] = n;
                            has[nc] = true;
                        }
                        kinds[nc] = shell::ovbar::CardKind::Hard;
                        self.ov_card[nc] = (Act::HdInsert(0), Act::HdEject(0));
                        nc += 1;
                    }
                    let cards: [shell::ovbar::Card<'_>; 14] =
                        core::array::from_fn(|i| shell::ovbar::Card {
                            kind: kinds[i],
                            label: core::str::from_utf8(&lab[i][..labn[i]]).unwrap_or(""),
                            name: has[i]
                                .then(|| core::str::from_utf8(&nm[i][..nmn[i]]).unwrap_or("")),
                            busy: busy[i],
                            tape: tapev[i],
                        });
                    let mut lv = [0i32; 4];
                    for (k, c) in [Ch::Psg, Ch::Scc, Ch::Mm, Ch::Pcm].into_iter().enumerate() {
                        lv[k] =
                            shell::mixwin::meter_db(u32::from(self.m.dev.sound.lvl.0[c as usize]));
                    }
                    let short = shell::menubar::short_name(name);
                    let oi = shell::ovbar::OvIn {
                        machine: short,
                        era: mach_gen(
                            name,
                            turbo_r,
                            self.m.dev.video.vdp.v9958,
                            self.m.dev.video.vdp.v9938,
                        ),
                        r800: self.m.cpu.r800,
                        ram_kb: 0,
                        monitor: self.disp.scr.video().monitor,
                        scan: self.disp.scr.video().scanlines != 0,
                        paused: self.misc.mode.paused(),
                        speed: self.pace.speed_pct as u32,
                        speed_max: self.pace.speed_max,
                        volume: self.audio.mixer.master,
                        muted: self.audio.mixer.master_mute,
                        meters: lv,
                        cards: &cards[..nc],
                    };
                    let hover = self.ovd.at(px, py);
                    let mut cv = overlay::Canvas {
                        buf: &mut back[..(w * h) as usize],
                        w,
                        h,
                        bgr: self.disp.scr.bgr,
                    };
                    let (sck, ocard) = (self.hid.kb.shortcuts, self.ov_card);
                    // 단추·카드 밑에 보이는 단축키 칩 (9.0.23 `menu_keys_for`)
                    let okeys = |h: shell::ovbar::Hit, out: &mut [u8; 40]| -> usize {
                        use shell::ovbar::Hit;
                        let a = match h {
                            Hit::Save => Act::QuickSave,
                            Hit::Load => Act::QuickLoad,
                            Hit::Pause => Act::RunPause,
                            Hit::Shot => Act::Screenshot,
                            Hit::Menu => Act::Menu,
                            Hit::Reset => Act::HardReset,
                            Hit::Card(usize::MAX) => Act::Media,
                            Hit::Card(k) => ocard.get(k).map_or(Act::None, |c| c.0),
                            _ => Act::None,
                        };
                        // 매체 카드의 키 = 그 창을 여는 키 (F6·F7·F8)
                        let a = match a {
                            Act::CartInsert(0) => Act::Slots,
                            Act::DiskInsert(0) => Act::Disks,
                            Act::TapeInsert => Act::TapeWin,
                            a => a,
                        };
                        sck.key_of(a)
                            .map_or(0, |(v, m)| shell::shortcuts::combo_name(v, m, out))
                    };
                    let rr = shell::ovbar::draw(
                        &mut cv,
                        &font::SMALL,
                        sc,
                        self.ov.on,
                        &oi,
                        hover,
                        &okeys,
                        &mut self.ovd,
                    );
                    match (rr, r) {
                        (Some(a), Some(b)) => Some((
                            a.0.min(b.0),
                            a.1.min(b.1),
                            (a.0 + a.2).max(b.2),
                            (a.1 + a.3).max(b.3),
                        )),
                        (Some(a), None) => Some((a.0, a.1, a.0 + a.2, a.1 + a.3)),
                        (None, b) => b,
                    }
                } else {
                    if was_on != 0 {
                        self.ovd = shell::ovbar::Drawn::new();
                        self.disp.scr.invalidate(); // 막대·판을 지우고 MSX 화면을 다시 그림 (다음 프레임에 통째로)
                    }
                    r
                }
            };
            // 프레임 프로파일러 띠 (시험판 + PROF.TXT): 화면 맨 위에 지난 1 초 요약 한 줄 (MSX 화면이 덮어 쓰므로 매 프레임 그림)
            // 메뉴를 남긴 채 옆에 뜬 창: 새 MSX 화면이 메뉴 자리를 덮었으면 적어 둔 메뉴 그림을 되돌린다 (창이 막 닫혀 메뉴로 돌아가는 사이의 한 프레임도 포함).
            // 메뉴로 돌아가지 않는 길이면 이 방식을 끝내고 MSX 화면만 올린다
            if !live && self.menu.back.is_none() && self.disp.behind.take().is_some() {
                shell::browse_ui::popup_anchor(None);
            }
            if let (Some(b), Some(buf), Some(rr)) = (
                self.disp.behind.as_ref(),
                self.disp.behind_buf.as_deref(),
                r,
            ) {
                behind_copy(b, buf, back, self.disp.mn.w, (rr.0, rr.1, rr.2, rr.3));
            }
            if live {
                // 화면 위 창이 떠 있음: 바로 올리지 않고 바뀐 곳을 모아 두었다가 창을 다시 그린 뒤 함께 올린다(창 자리가 깜빡이지 않게)
                if let Some(r) = r {
                    self.disp.live_dirty = Some(match self.disp.live_dirty {
                        None => r,
                        Some(o) => (o.0.min(r.0), o.1.min(r.1), o.2.max(r.2), o.3.max(r.3)),
                    });
                    self.disp.live_redraw = true;
                }
            }
            // 화면 맞추기: 창이 없고 보통 속도 이하일 때, 화면이 새로 그리기 바로 앞까지 기다렸다가 올린다
            let sync = !live
                && !self.pace.free_run
                && !self.pace.speed_max
                && !self.pace.turbo_hold
                && self.pace.speed_pct <= 100;
            if sync && let Some(v) = self.disp.vsync.as_mut() {
                v.set_height(self.disp.mn.h);
                vs_wait = v.before_copy(f0, self.pace.frame_tsc);
            }
            if !live && let Some(r) = r {
                let c0 = self.disp.vsync.as_mut().map(|v| {
                    use shell::vsync::Beam;
                    (v.beam.now(), v.beam.line())
                });
                if self.disp.direct {
                    hal::uefi::gop::direct_copy(&self.disp.mn, back, self.disp.mn.w, r);
                } else {
                    self.disp.gop.blt(t, back, self.disp.mn.w, r);
                }
                if let (Some(v), Some((c0, l0))) = (self.disp.vsync.as_mut(), c0) {
                    v.after_copy(c0, l0, (r.1, r.3));
                }
                // 화면 점검 (시험판): 올린 30 장에 한 번, 화면 메모리가 뒤 버퍼와 같은지 줄마다 네 점
            } else if let Some(v) = self.disp.vsync.as_mut() {
                v.nothing_shown(); // 바뀐 것이 없거나 창이 떠 있음: 올린 틈을 이어 재지 않음
            }
        } // 'screen
        usbled::redraw(); // 방금 올린 MSX 화면이 표시등을 덮었을 수 있다
        usbled::tick();
        self.pace.frames += 1;
        bootlog::run_beat(5); // 한 프레임을 다 돌았음
        if self.pace.frames == 1 {
            bootlog::boot_ok();
        }
        let f1 = hal::time::tsc();
        perf.add(Sec::Video, (f1 - v0).saturating_sub(vs_wait));
        perf.add(Sec::Idle, vs_wait);
        prof.add(Zone::Draw, (f1 - v0).saturating_sub(vs_wait));
        prof.add(Zone::Idle, vs_wait);
        // 시험판: 화면이 부드러웠는지 (찢김·늦음·같은 그림 두 번·올린 틈) — 10 초마다 보고, 탈이 있으면 그때, 없으면 1 분에 한 줄 (부팅 기록 자리를 아낌)
        // 1 초마다 요약 → 띠 글·부팅 기록 (PROF.TXT 가 있으면 1 초마다, 없으면 1 분마다 — 부팅 기록 자리 24 KiB 를 아끼려고)
        // 가끔 생기는 늦음은 1 분에 1 초 재는 것으로는 안 잡혀, 늦은 프레임은 따로 남긴다
        self.pace.busy += (f1 - f0).saturating_sub(vs_wait);
        // 9.0.23 `fe_speed_pct`: 플로피 모터가 돌며 접근 중이거나 하드를 읽고 쓰는 중(`DiskAccel`, 마지막 접근 뒤 200 ms), 인쇄하는 동안은 제한 없이
        // 열 막기: 1 초쯤마다 (뜨거우면 클럭 상한을 내림)
        if self.pace.frames % 60 == 30 {
            let _ = hal::uefi::heat_guard();
        }
        let hd_n = self.m.dev.media.ide.accesses();
        if hd_n != self.hd_act.0 {
            self.hd_act = (hd_n, f1);
        }
        let hd_busy = self.cur.disk_accel != Some(false)
            && self.hd_act.1 != 0
            && f1 - self.hd_act.1 < tsc_hz / 5;
        let fdc = &self.m.dev.media.fdc;
        let loading = self.cur.disk_accel != Some(false)
            && fdc.motor
            && (0..2).any(|k| {
                fdc.drv[k].data.is_some()
                    && self.m.cpu.cycles.get().wrapping_sub(fdc.last_access[k]) < 3_579_545 / 6
            });
        // 소리가 나는 중이면(MSX 음원·MIDI 무엇이든 3 초 안에 들릴 만큼 났거나, MSX 가 3 초 안에 MIDI 바이트를 보냄) 디스크 가속을 하지 않는다 (2026-12-16 실기:
        // 곡 중간에 MSX 프로그램이 하드에 INI 를 저장하자 0.2 초 최대 속도 + 소리 끔 → 스피커에서 끊김. WAV 녹음은 MSX 시간이라 멀쩡해 보였다).
        // 음원은 디스크와 상관없이 제 박자로 울려야 한다 (마스터님). 읽기·쓰기는 보통 속도로 될 뿐 소리는 이어진다
        let recent = |at: u64| at != 0 && f1.saturating_sub(at) < tsc_hz * 3;
        let music = recent(self.audio.midi_sent_at) || recent(self.audio.loud_at);
        // I-O 동작음 음량을 올려 두었으면 디스크·인쇄를 빨리 감지 않는다 (빨리 감는 동안은 소리를 안 내므로 동작음을 들을 수 없음)
        let io_snd = self.m.dev.sound.vol_io > 0;
        if self.pace.speed_max
            || self.pace.turbo_hold
            || (loading && !music && !io_snd)
            || (hd_busy && !music && !io_snd)
            || (self.prn.mode != 0 && self.prn.len != 0 && !io_snd)
        {
            self.pace.target = f1; // 최대 속도: 기다리지 않음 (9.0.23 `fe_speed_pct() == 0`)
            self.pace.free_run = true;
        } else {
            self.pace.free_run = false;
            let frame = self.pace.frame_tsc;
            match self.disp.vsync.as_ref() {
                // 화면이 박자: 다음 화면 시작에 맞춰 시작 (화면 60.00 Hz 와 MSX 59.92 Hz 가 엇갈려 밀리지 않게, 9.0.23 `lock`)
                Some(v) if !live && self.pace.speed_pct == 100 && v.locks(frame) => {
                    self.pace.target = v.next_start(f1);
                }
                _ => {
                    self.pace.target += frame * 100 / self.pace.speed_pct.clamp(10, 1000);
                }
            }
        }
        if f1 > self.pace.target && !self.pace.free_run {
            self.pace.late += 1;
        }
        if f1 > self.pace.next_scan {
            self.pace.next_scan = f1 + tsc_hz * 2;
            hal::uefi::usbkbd::scan(t); // 새로 꽂힌 USB 키보드 (구성이 그대로면 바로 돌아옴)
            self.hid.inp.scan(t); // 새로 꽂힌 마우스·게임패드
        }
    }

    /// 창이 떠 있는 동안의 입출력: 서비스 완료 큐·네트워크·저장 일은 그대로 돌리고, 마우스·게임패드는 비운다(키는 창이 받음) (옛 매크로 `live_io!`)
    fn live_io(&mut self, env: &mut FrameEnv<'_>, mut usb: Option<&mut io_boot::Storage>) {
        let (t, tsc_hz, t_start, name) = (env.t, env.tsc_hz, env.t_start, env.name);
        let ms = |tsc: u64| ((tsc - t_start) * 1000 / tsc_hz) as u32;
        if let Some(st) = usb.as_mut() {
            while let Some(e) = st.poll_mouse() {
                self.hid.inp.feed_own_mouse(
                    i32::from(e.dx),
                    i32::from(e.dy),
                    i32::from(e.wheel),
                    e.buttons,
                ); // 창 위에서는 PC 포인터가 쓴다 (`inp.take_ptr`)
            }
            self.hid.inp.set_own_pads(st.pad_mask());
            self.hid.inp.set_own_mouse(st.mouse_now());
            while let Some((kind, ps)) = st.poll_pad() {
                if matches!(
                    kind,
                    usb_host::padmap::Kind::Joystick | usb_host::padmap::Kind::Gamepad
                ) {
                    self.hid.inp.feed_own_pad(ps.idx, ps.joy);
                }
            }
        }
        // 펌웨어 길 마우스·PS/2·터치패드는 넘겨받은 USB 가 없어도 받는다 (메뉴·창의 PC 포인터)
        self.hid.inp.poll(t, ms(hal::time::tsc()));
        // 창이 떠 있어도 새로 꽂힌 펌웨어 길의 키보드·마우스·게임패드를 찾는다
        let now = hal::time::tsc();
        if now > self.pace.next_scan {
            self.pace.next_scan = now + tsc_hz * 2;
            hal::uefi::usbkbd::scan(t);
            self.hid.inp.scan(t);
        }
        let (jo, _) = self.hid.inp.frame(self.hid.kb.key_down(), true, 65536); // MSX 마우스로는 안 보냄 (PC 포인터 몫은 `inp` 가 따로 쌓아 둠)
        self.menu.pad_start |= jo.start;
        let pz = self.prof.now();
        img_io_sync(
            &mut self.m,
            self.link.hard.is_some(),
            usb.as_mut().map(|s| -> &mut io_boot::Storage { s }),
            tsc_hz,
        );
        state_step(
            &mut self.stsave,
            usb.as_deref_mut().map(|s| -> &mut io_boot::Storage { s }),
            &mut self.link.fwv,
            tsc_hz,
            self.m.frame,
        );
        // `shot_step` 이 `self` 를 통째로 빌리므로 펌웨어 볼륨은 잠시 꺼냈다 돌려 놓는다
        match usb.as_deref_mut() {
            Some(s) => self.shot_step(env.t, tsc_hz, Some(s)),
            None => {
                let mut fwv = self.link.fwv.take();
                let v = fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol);
                self.shot_step(env.t, tsc_hz, v);
                self.link.fwv = fwv;
            }
        }
        state_say(&mut self.stsave, &mut self.disp.toast); // 창이 떠 있어도 저장이 끝나면 바로 알림
        if let Some(st) = usb.as_mut() {
            usbmenu::pump(st, self.link.hard.as_mut(), self.link.disk_sync.as_mut());
            if st.net_event() {
                msx::net_event(&mut self.m);
            }
            if let Some(b) = self.link.bhd.as_mut() {
                b.service(&mut self.m.dev.media.ide);
                b.tick_busy(tsc_hz);
            }
            if let Some(hd) = self.link.hard.as_mut() {
                hd.service(st, &mut self.m.dev.media.ide);
                hd.service_img(st, &mut self.m.dev.media.vhd.img);
                hd.tick_busy(tsc_hz);
            }
            if let Some(ds) = self.link.disk_sync.as_mut() {
                ds.tick(st, &mut self.m.dev.media.fdc.drv, hal::time::tsc(), tsc_hz);
            }
            if !shell::doneroute::bg_busy() // 상태를 쓰는 중에는 SRAM 쓰기(끝을 기다림)를 미룬다
                && !usbmenu::sync_waiting() // 파일 답을 기다리며 돌리는 프레임에서도 미룬다 (기다림 속에서 또 기다리지 않게)
                && let Some(sc) = self.misc.sram_ctl.as_mut()
            {
                let sto: &mut io_boot::Storage = st;
                sc.tick(
                    &mut self.m,
                    hal::time::tsc(),
                    tsc_hz,
                    &sram_src(&self.cs.sram_rom, &self.cs.sram_special, name),
                    sto,
                ); // 바뀐 카트리지 SRAM·플래시를 USB 로 (바뀐 지 2 초 뒤)
            }
        }
        self.prof.since(Zone::Usb, pz);
    }

    /// 지금 기계·설정에서 기종별 설정 기록(`envs`)을 갱신한다 (옛 매크로 `sync_env!`). `hds` = IDE 마스터·슬레이브 하드 이미지 경로, `name` = 기종 이름.
    fn sync_env(
        &self,
        hds: (&str, &str),
        pers: &mut usbmenu::Persist,
        name: &str,
        cmos_battery: bool,
    ) {
        // 슬롯마다 특수 카트리지 설정 값 (9.0.23 `cart_special[n]`): 꽂힌 특수 카트리지는 종류에서, 슬롯 없는 Makoto·Dual PSG 는 슬롯 A 칸에 적는다 (이 판은 슬롯을 쓰지 않는 장치)
        let kinds = self.cs.specials.present_kinds(&self.m);
        let mut codes: [i32; msx::CART_SLOTS] = core::array::from_fn(|n| {
            if self.m.dev.slots.carts[n].is_none() {
                return 0;
            }
            let k = if kinds[n] >= 0 {
                kinds[n]
            } else if self.cs.sram_special[n] {
                self.cs.boot_sp[n]
            } else {
                -1
            };
            if k >= 0 {
                msx_core::spcat::setting_of_kind(i32::from(k))
            } else {
                0
            }
        });
        if codes[0] == 0 {
            if self.m.dev.ext.makoto.on {
                codes[0] = msx_core::spcat::setting_of_kind(settings::MAKOTO_KIND);
            } else if self.m.dev.ext.dual.on {
                codes[0] = msx_core::spcat::setting_of_kind(settings::DUAL_PSG_KIND);
            }
        }
        let snap = shell::envrec::Snap {
            slot_expand: i32::from(self.cur.slot_expand.unwrap_or(0)),
            mouse_port: i32::from(self.hid.inp.st.mouse_port) + 1, // 9.0.23 `mouse_port`: 0 없음 · 1 포트 1 · 2 포트 2
            invx: self.hid.inp.st.mcfg.inv_x,
            invy: self.hid.inp.st.mcfg.inv_y,
            lock: self.hid.inp.st.mcfg.lock,
            special: codes,
            hd: hds.0,
            hd2: hds.1,
            vhd: core::array::from_fn(|i| {
                (
                    self.cur.vhd_dir(i).unwrap_or(""),
                    i32::from(self.cur.vhd_size[i].0),
                    i32::from(self.cur.vhd_size[i].1),
                )
            }),
            mm_auto: -1,
            present: core::array::from_fn(|n| self.m.dev.slots.carts[n].is_some()),
        };
        let envs = &mut *pers.envs;
        envs.save_current(name, &snap);
        let rtc = (self.m.dev.io.rtc.on && cmos_battery).then(|| {
            [
                self.m.dev.io.rtc.regs[1],
                self.m.dev.io.rtc.regs[2],
                self.m.dev.io.rtc.regs[3],
            ]
        });
        envs.cmos_capture(
            name,
            rtc.as_ref(),
            self.m.dev.io.s1985.then_some(&self.m.dev.io.s1985_ram),
            &snap,
        );
    }

    /// `cur` 를 지금 상태로 맞추고(`sync_cur`) 설정 파일로 쓴다 → 결과 (쓸 곳이 없으면 `None`) (옛 매크로 `save_cur!`). `usb` 는 넘겨받은 USB(`main_loop` 의 `usbio`), 없으면 펌웨어 볼륨.
    fn save_cur(
        &mut self,
        env: &mut SaveEnv<'_>,
        usb: Option<&mut io_boot::Storage>,
    ) -> Option<Option<usbmenu::SaveRes>> {
        self.sync_settings(env.video);
        self.sync_env(env.hds, env.pers, env.name, env.cmos_battery);
        let (t, tsc_hz, pers, set_scratch, sc_file_last) = (
            env.t,
            env.tsc_hz,
            &mut *env.pers,
            &mut *env.set_scratch,
            &mut *env.sc_file_last,
        );
        match usb {
            Some(st) => {
                usbmenu::finish_all(
                    st,
                    &mut self.m.dev.media.fdc.drv,
                    self.link.hard.as_mut(),
                    self.link.disk_sync.as_mut(),
                    tsc_hz,
                );
                if set_scratch.is_none() {
                    *set_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
                }
                match set_scratch.as_deref_mut() {
                    Some(sc) => {
                        let r = pers.save_settings_res(st, tsc_hz, sc, &self.cur);
                        // 9.0.23 `settings_flush` 끝의 `sc_file_save`: 단축키 글 파일 (글이 바뀌었거나 아직 없을 때만)
                        if let Some(w) = pers.save_sc_file(
                            st,
                            tsc_hz,
                            sc,
                            &self.cur.shortcuts.unwrap_or_default(),
                            &mut *sc_file_last,
                        ) {
                            w.report(shell::wnote::What::Settings, shell::shortcuts::SAVE_PATH);
                        }
                        Some(r)
                    }
                    None => Some(Some(usbmenu::SaveRes::Fail)),
                }
            }
            None => self.link.fwv.as_deref_mut().map(|f| {
                let r = pers.save_settings_res(f, tsc_hz, &mut [], &self.cur);
                if let Some(w) = pers.save_sc_file(
                    f,
                    tsc_hz,
                    &mut [],
                    &self.cur.shortcuts.unwrap_or_default(),
                    &mut *sc_file_last,
                ) {
                    w.report(shell::wnote::What::Settings, shell::shortcuts::SAVE_PATH);
                }
                r
            }),
        }
    }

    /// [`App::save_cur`] 의 자동 저장용: 넘겨받은 USB 에 쓰기를 걸어만 두고 돌아온다 (결과는 `doneroute::set_take`).
    /// `None` = 다른 파일도 함께 써야 하니 기다리는 저장으로, `Some(None)` = 설정 글이 너무 큼
    fn save_cur_post(
        &mut self,
        env: &mut SaveEnv<'_>,
        st: &mut io_boot::Storage,
    ) -> Option<Option<Result<(), usbmenu::SaveRes>>> {
        self.sync_settings(env.video);
        self.sync_env(env.hds, env.pers, env.name, env.cmos_battery);
        if env
            .pers
            .save_needs_wait(&self.cur.shortcuts.unwrap_or_default(), *env.sc_file_last)
        {
            return None;
        }
        Some(env.pers.save_settings_post(st, &self.cur))
    }

    /// `cur` 를 지금 믹서·입력·화면·상태 아이콘·리셋 설정·VDP 에서 다시 모은다 (`sync_cur`).
    fn sync_settings(&mut self, video: &shell::fx::Video) {
        sync_cur(
            &mut self.cur,
            &self.audio.mixer,
            &self.hid.inp,
            video,
            &self.disp.icons,
            self.reset.flags(),
            &self.m.dev.video.vdp,
        );
    }

    /// 맡길 코어가 없는 길의 SRAM 저장: 파일을 쓰는 프레임에만 소리를 비우고 멈춘 시간으로 적는다 (되풀이 소리·지연 늘기 방지)
    fn sram_tick_fw(&mut self, now: u64, tsc_hz: u64, name: &str) {
        let Some(sc) = self.misc.sram_ctl.as_ref() else {
            return;
        };
        let writes = sc.due_now(&mut self.m, now);
        let tick = |a: &mut Self| {
            if let Some(fv) = a.link.fwv.as_deref_mut()
                && let Some(sc) = a.misc.sram_ctl.as_mut()
            {
                sc.tick(
                    &mut a.m,
                    now,
                    tsc_hz,
                    &sram_src(&a.cs.sram_rom, &a.cs.sram_special, name),
                    fv,
                );
            }
        };
        if writes {
            self.blocking(tick);
        } else {
            tick(self);
        }
    }

    /// 어쩔 수 없이 기다리는 일 동안 소리 링을 비우고 끝나면 시간을 보정한다 (`blocking` 과 같고 `body` 가 `App` 전체를 빌림).
    fn blocking<R>(&mut self, body: impl FnOnce(&mut Self) -> R) -> R {
        let b0 = hal::time::tsc();
        if let Some(h) = self.sd.dev.as_mut() {
            shell::audio::silence_ring(h);
        }
        let r = body(self);
        bootlog::diag_waited(b0, "blocking"); // diag 전용 (제품판은 빈 함수)
        self.pace.target = hal::time::tsc();
        self.pace.paused += self.pace.target - b0;
        self.perf.resume(self.pace.target);
        r
    }

    /// 지금 소리가 나는 출력 줄의 값 (속성 창 "소리 남" 표시)
    fn snd_now(&self) -> u8 {
        let d = self.sd.dev.as_ref();
        shell::sndsel::playing(d.map(|d| d.kind()), d.is_some_and(shell::audio::AudioOut::digital))
            .map_or(shell::propwin::AUDIO_NOW_NONE, |e| e.value())
    }

    /// F10 메뉴 막대가 읽는 현재 상태 (옛 매크로 `mb_env!`). `App` 밖 지역 값은 `MbIn` 으로 빌려 받는다.
    fn mb_env(&self, e: &MbIn<'_>) -> MbEnv {
        let mut da = [0u8; 40];
        let mut db = [0u8; 40];
        let (na, nb) = (
            base40(&self.cs.pick_name[..e.len.0], &mut da),
            base40(&self.cs.pick_name_b[..e.len.1], &mut db),
        );
        let kinds = self.cs.specials.present_kinds(&self.m);
        fn base(p: &str) -> &str {
            shell::mediactl::split_path(p).1
        }
        let mut tape_files_ = [msx_core::tape::TapeFile::default(); msx_core::tape::TAPE_FILES_MAX];
        let tape_n_ = self.m.dev.io.tape.scan(&mut tape_files_);
        let mut ti = [0u8; 40];
        let tn = if self.m.dev.io.tape.loaded() {
            let mut w = Cursor { b: &mut ti, n: 0 };
            let nm = head40(base(
                core::str::from_utf8(&self.cs.tape_name.0[..self.cs.tape_name.1]).unwrap_or(""),
            ));
            let _ = write!(
                w,
                "{} ({} / {})",
                core::str::from_utf8(&nm.0[..nm.1]).unwrap_or(""),
                self.m.dev.io.tape.pos(),
                self.m.dev.io.tape.size()
            );
            if w.n == 0 {
                let _ = write!(
                    w,
                    "({} / {})",
                    self.m.dev.io.tape.pos(),
                    self.m.dev.io.tape.size()
                ); // 이름이 길면 위치만
            }
            w.n
        } else {
            0
        };
        MbEnv {
            paused: self.misc.mode.paused(),
            speed: self.pace.speed_pct,
            speed_max: self.pace.speed_max,
            muted: self.audio.mixer.master_mute,
            master: self.audio.mixer.master,
            slot_ok: core::array::from_fn(|n| shell::cartctl::slot_available(&self.m, n)),
            sp_kinds: kinds,
            // 합친 카트리지(2026-12-20): 59·68 어느 쪽이든 꽂혀 있으면 줄이 보임 (유선 줄은 유선 랜카드도 있어야, 무선 줄은 칩이 없어도 보임 — 창이 이유를 알려 줌)
            net_wired: self.menu.wired_card && shell::cartctl::net_cart_slot(&kinds).is_some(),
            net_wifi: shell::cartctl::net_cart_slot(&kinds).is_some(),
            cart: core::array::from_fn(|n| {
                self.m.dev.slots.carts[n].as_ref().map(|c| c.mapper.name())
            }),
            cart_name: core::array::from_fn(|n| {
                // 9.0.23 cart_name: 특수 카트리지 = 그 이름(spcat), 롬 = 파일 이름
                if self.m.dev.slots.carts[n].is_none() {
                    return ([0u8; 40], 0);
                }
                let kind = if kinds[n] >= 0 {
                    kinds[n]
                } else if self.cs.sram_special[n] {
                    self.cs.boot_sp[n]
                } else {
                    -1
                };
                match msx_core::spcat::by_kind(i32::from(kind)) {
                    Some(sp) if kind >= 0 => head40(sp.name),
                    _ => head40(base(
                        core::str::from_utf8(&self.cs.sram_rom[n].0[..self.cs.sram_rom[n].1])
                            .unwrap_or(""),
                    )),
                }
            }),
            cart_at: core::array::from_fn(|n| self.m.dev.slots.cart_at.get(n).copied().flatten()),
            subslotted: self.m.mem.subslotted,
            drives: if self
                .m
                .dev
                .slots
                .carts
                .iter()
                .flatten()
                .any(|c| matches!(c.mapper, Mapper::Vhd))
            {
                2
            } else if self.m.dev.media.fdc_kind != 0 {
                self.m.dev.media.fdc.ndrives.clamp(0, 2) as u8
            } else {
                0
            },
            disk: [(da, na), (db, nb)],
            tape_info: (ti, tn),
            hard_name: if self.link.hard.is_some() || self.link.bhd.is_some() {
                head40(base(e.hard))
            } else {
                ([0u8; 40], 0)
            },
            tape_files: tape_files_,
            tape_n: tape_n_,
            tape_at: self.m.dev.io.tape.pos(),
            vhd_text: core::array::from_fn(|i| {
                let mut s = [0u8; 120];
                let mut w = Cursor { b: &mut s, n: 0 };
                let _ = write!(
                    w,
                    "{}  {}",
                    shell::menubar::VHD_NAMES[i],
                    e.ini.vhd_dir(i).unwrap_or(tr(S::MbVhdNone))
                );
                let n = w.n;
                head40(core::str::from_utf8(&s[..n]).unwrap_or(""))
            }),
            prn_preview: self.prn.preview,
            prn_mode: self.prn.mode,
            front_sw: self.cur.fw_switch == Some(true),
            vhd_set: core::array::from_fn(|i| e.ini.vhd_dir(i).is_some()),
            hard2_name: if !e.hd2.is_empty() {
                head40(base(e.hd2))
            } else {
                ([0u8; 40], 0)
            },
            midi: self.m.dev.io.midi.hw || msx::midi_jacks(&self.m.dev) != 0,
            reset_cart: self.reset.after_cart,
            reset_disk: self.reset.after_disk,
            reset_hd: self.reset.hd_ins,
            reset_hd_eject: self.reset.hd_eject,
            reset_vhd: self.reset.vhd_ins,
            vhd_any: (0..msx_core::vhd::VHD_N).any(|n| e.ini.vhd_dir(n).is_some()),
            sc: self.hid.kb.shortcuts,
            rec_audio: self.rec.wav.is_some(),
            rec_video: self.rec.vid.is_some(),
            wp: [
                self.m.dev.media.fdc.drv[0].wp,
                self.m.dev.media.fdc.drv[1].wp,
            ],
            tape: self.m.dev.io.tape.loaded(),
            tape_port: e.tape_port,
            hd: self.link.hard.is_some() || self.link.bhd.is_some(),
            hd2: !e.hd2.is_empty(),
            recent: self.cur.recent,
            era: mach_gen(
                e.name,
                e.turbo_r,
                self.m.dev.video.vdp.v9958,
                self.m.dev.video.vdp.v9938,
            ),
            mach: head40(shell::menubar::short_name(e.name)),
            sp_missing: self
                .cs
                .sp_avail
                .iter()
                .enumerate()
                .fold(0u128, |b, (k, &v)| if v < 0 { b | 1 << k } else { b }),
            disk_busy: core::array::from_fn(|k| {
                self.m.dev.media.fdc.motor
                    && self
                        .m
                        .cpu
                        .cycles
                        .get()
                        .wrapping_sub(self.m.dev.media.fdc.last_access[k])
                        < 3_579_545 / 6
            }),
            tape_busy: self.m.dev.io.tape.loaded() && self.m.dev.io.tape.motor(),
            hd_busy: self.link.hard.as_ref().is_some_and(|h| h.busy)
                || self.link.bhd.as_ref().is_some_and(|b| b.busy),
            snd_lvl: core::array::from_fn(|i| {
                let c = Ch::ALL[i];
                (!matches!(c, Ch::Key | Ch::Io)
                    && shell::sndsw::present(&self.m.dev, c)
                    && !self.audio.mixer.mute[i])
                    .then(|| self.m.dev.sound.lvl.0[i])
            }),
        }
    }

    /// 진단 글(시스템 보기·DIAG.TXT)을 `buf` 에 쓰고 길이를 돌려준다 (옛 매크로 `diag_text!`). `usb` 는 넘겨받은 USB(`main_loop` 의 `usbio`).
    fn diag_text(
        &self,
        env: &mut DiagEnv<'_>,
        usb: Option<&io_boot::Storage>,
        buf: &mut [u8],
    ) -> usize {
        let (tsc_hz, t_start, name, profile, disk_write) = (
            env.tsc_hz,
            env.t_start,
            env.name,
            env.profile,
            env.disk_write,
        );
        let (ps2, n_usb, mkbd, b2c, key_layout) =
            (env.ps2, env.n_usb, env.mkbd, env.b2c, env.key_layout);
        let (mm_w, mm_h, blt_us, copy_us, wc_pages, scsi, slot_exp) = (
            env.mm_w,
            env.mm_h,
            env.blt_us,
            env.copy_us,
            env.wc_pages,
            env.scsi,
            env.slot_exp,
        );
        let (perf, st_log) = (&self.perf, env.st_log);
        let frame_prof = "";
        let media = &mut *env.media;
        let wall = hal::time::tsc() - t_start;
        let el = wall.saturating_sub(self.pace.paused).max(1);
        let mut usb_l = [0u8; 200];
        let mut uc = Cursor {
            b: &mut usb_l,
            n: 0,
        };
        let _ = match usb {
            Some(s) => write!(
                uc,
                "taken over (reserved core {}, {}, keyboard {}, mouse {}), disk write {}",
                s.cpu(),
                if s.is_exfat() { "exFAT" } else { "FAT" },
                s.has_keyboard(),
                s.has_mouse(),
                if disk_write { "on" } else { "off" },
            ),
            None => write!(uc, "not taken over (firmware USB)"),
        };
        // 진단 저장 결과 (시험판 전용 — DIAG.TXT)
        let un = uc.n;
        let mut key_l = [0u8; 240];
        let mut kc = Cursor {
            b: &mut key_l,
            n: 0,
        };
        let (lost, ticks) = hal::uefi::ps2::stats();
        let _ = write!(
            kc,
            "ps2 present={} detached={} lost={} ticks={}, usb kbd {} (now {}) used={}, mkbd {} b2c {:?}, bytes {}, layout {}, remapped keys {}",
            ps2.0,
            ps2.1,
            lost,
            ticks,
            n_usb,
            hal::uefi::usbkbd::count(),
            self.hid.kb.usb_seen,
            mkbd,
            b2c,
            self.hid.kb.bytes_in,
            key_layout,
            self.hid.remap.iter().filter(|&&c| c != 0).count()
        );
        let kn = kc.n;
        let nreg = if self.m.dev.video.vdp.v9968 {
            59
        } else if self.m.dev.video.vdp.v9938 {
            48
        } else {
            8
        };
        fill_media(
            media,
            &self.m,
            &self.cs.specials.present_kinds(&self.m),
            &self.cs.boot_sp,
            &self.cs.sram_rom,
            &self.cs.sram_special,
            core::str::from_utf8(&self.cs.tape_name.0[..self.cs.tape_name.1]).unwrap_or(""),
            scsi,
            slot_exp,
            (self.pace.speed_pct, self.pace.speed_max),
        );
        let d = shell::diag::Diag {
            version: shell::aboutwin::PRODUCT,
            uptime_ms: wall * 1000 / tsc_hz,
            frames: self.pace.frames,
            late: self.pace.late,
            resync: self.pace.resync,
            fps_x100: self.pace.frames * 100 * tsc_hz / el,
            busy_pct: self.pace.busy * 100 / el,
            perf,
            video: shell::diag::Video {
                w: self.disp.mn.w,
                h: self.disp.mn.h,
                bgr: self.disp.mn.bgr,
                mm_w,
                mm_h,
                img_w: self.disp.scr.out_w,
                img_h: self.disp.scr.out_h,
                x0: self.disp.scr.x0,
                y0: self.disp.scr.y0,
                blt_us,
                copy_us,
                wc_pages,
                direct: self.disp.direct,
            },
            machine: name,
            machine_id: profile.id,
            vdp_kind: if self.m.dev.video.vdp.v9968 {
                "V9968"
            } else {
                profile.vdp
            },
            vdp_reg: &self.m.dev.video.vdp.reg[..nreg],
            vdp_stat: &self.m.dev.video.vdp.stat[..],
            g3: self
                .m
                .dev
                .ext
                .geo3d
                .as_deref()
                .map(|g| shell::diag::G3Info {
                    skip: g.cnt_skip,
                    draw: g.cnt_draw,
                    cull: g.cnt_cull,
                    busy: g.busy(),
                }),
            v9: self.m.dev.video.v9.as_ref().map(|v| shell::diag::V9Info {
                regs: &v.regs,
                mode: v.mode,
                shown: v.shown,
                sysreset: v.sysreset,
                pending: v.pending,
                on_screen: self.disp.scr.v9_on,
            }),
            media,
            snd_status: self.sd.status,
            snd_codec: self.sd.info.as_str(),
            snd: &self.audio.snd,
            snd_dev_hz: self.audio.snd.consumed * tsc_hz / el,
            mixer: &self.audio.mixer,
            present: core::array::from_fn(|i| self.m.dev.ch_present(Ch::ALL[i])),
            usb: core::str::from_utf8(&usb_l[..un]).unwrap_or(""),
            keys: core::str::from_utf8(&key_l[..kn]).unwrap_or(""),
            state_log: st_log,
            prof: Some(profile),
            frame_prof,
        };
        let mut out = shell::diag::Buf { b: &mut *buf, n: 0 };
        let _ = shell::diag::write(&d, &mut out);
        // 무선 드라이버 줄(ath10k `ATH.…`) — 부팅 기록에서 골라 (시험판 전용)
        out.n
    }

    /// 화면 위 창이 떠 있는 동안 다음 프레임 때가 되었는가
    fn frame_due(&self) -> bool {
        hal::time::tsc() >= self.pace.target
    }

    /// 뒤에서 쓰는 상태 저장이 끝날 때까지 MSX 를 돌리며 기다린다 (창 안에서)
    fn state_wait(&mut self, l: &mut LiveLoc<'_, '_>) {
        while self.stsave.as_ref().is_some_and(stsave::StSave::busy) {
            self.live_wait(l);
        }
    }

    /// 끝낼 때: 쓰는 중인 상태 저장을 마저 쓴다(MSX 는 더 돌지 않음). 실패했거나 2 분 안에 안 끝나면 알릴 글
    fn state_finish(
        &mut self,
        mut usb: Option<&mut io_boot::Storage>,
        tsc_hz: u64,
    ) -> Option<&'static str> {
        let end = hal::time::tsc() + 120 * tsc_hz;
        while self.stsave.as_ref().is_some_and(stsave::StSave::busy) {
            if hal::time::tsc() > end {
                return Some(usbmenu::SaveRes::Timeout.text());
            }
            if let Some(st) = usb.as_deref_mut() {
                usbmenu::pump(st, self.link.hard.as_mut(), self.link.disk_sync.as_mut());
            }
            state_step(
                &mut self.stsave,
                usb.as_deref_mut(),
                &mut self.link.fwv,
                tsc_hz,
                self.m.frame,
            );
        }
        self.stsave
            .as_mut()
            .and_then(stsave::StSave::take_done)
            .filter(|r| *r != usbmenu::SaveRes::Saved)
            .map(usbmenu::SaveRes::text)
    }

    /// 창 안에서 쉰 시간을 성능 기록의 "쉼" 에 넣는다
    fn rested(&mut self, dt: u64) {
        self.perf.add(Sec::Idle, dt);
        self.prof.add(Zone::Idle, dt);
    }

    /// 창 안 대기: 다음 프레임 때가 되면 한 프레임(MIDI 롬 읽기 이어가기 + `live_tick`), 아니면 잠깐 쉼 (옛 매크로 `live_wait!` 의 몸통)
    fn live_wait(&mut self, l: &mut LiveLoc<'_, '_>) {
        // 시험판: 어느 창이든 떠 있는 동안에도 기록을 파일에 (창을 연 채 전원을 끄면 남지 않았음). 2 초마다, IO 코어에 걸어만 두고 기다리지 않음
        self.misc.mode = self.misc.mode.waiting(); // 대기 고리 = 창이 떠 있음 (메뉴 막대는 `Menu` 그대로)
        bootlog::run_beat(9); // 창이 떠 있는 대기 고리
        if self.frame_due() {
            bootlog::run_beat(91); // 멈춤 기록의 `run.N` 으로 어디서 멈췄는지 안다: 91 = 롬 이어 읽기
            self.midi_pump(l.env.t, l.env.tsc_hz, &mut *l.usbio, &mut *l.set_scratch); // 창이 떠 있는 동안에도 MIDI 롬·SoundFont 읽기를 계속 (MIDI 탭에서 롬을 고른 뒤 창 안에서 읽힘)
            self.rom_pump(l.env.t, l.env.tsc_hz, &mut *l.usbio, l.env.name); // 소리 탭에서 켠 롬도
            bootlog::run_beat(92); // 92 = 창 뒤의 MSX 한 프레임
            self.live_tick(&mut l.env, l.usbio.as_mut(), None);
        } else {
            bootlog::run_beat(93); // 93 = 쉼
            let dt = win_rest(l.env.t, self.pace.target, l.env.tsc_hz);
            self.rested(dt);
        }
        bootlog::run_beat(97); // 97 = 창으로 돌아감 (그리기·키·창의 일)
    }

    /// 확인·고르기 창 (9.0.23 창 15, `shell::askwin`): MSX 화면을 다시 올리고 창을 띄워 키를 기다린다. 끝나면 화면·키를 되돌려 놓고 답을 돌려준다 (옛 매크로 `ask_window!`)
    /// `kind` = 끝내기·PC 다시 시작 확인·하드용 카트리지 고르기, `hd_ver` = 이미지 안 NEXTOR.SYS 버전(고르기 창의 처음 포인트)
    fn ask_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        kind: shell::askwin::Kind,
        hd_ver: u8,
    ) -> shell::askwin::Answer {
        let mut mk = MenuKeys::default();
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::InPlace);
        let sc = (self.disp.mn.h / 540).max(1);
        let mut win = shell::askwin::AskWin::new(kind, hd_ver);
        let mut redraw = true;
        let mut ans = shell::askwin::Answer::Pending;
        self.win_open(l.env.t);
        self.disp.live_dirty = None;
        let mut homed = false;
        while ans == shell::askwin::Answer::Pending {
            if redraw || core::mem::take(&mut self.disp.live_redraw) {
                redraw = false;
                let ptr = self.ptr_draw(sc);
                self.disp
                    .paint(l.env.t, ptr, |cv| win.draw(cv, &font::SMALL, sc));
                // 처음 그린 뒤: 마우스·터치패드가 있으면 포인터를 물어보는 곳으로
                if !core::mem::replace(&mut homed, true)
                    && self.hid.inp.ptr_seen
                    && self.hid.inp.st.set.count() > 0
                    && self.hid.inp.st.mcfg.on
                    && self.cur.mouse_menu != Some(false)
                    && let Some((x, y)) = win.home()
                {
                    (self.menu.ptr_x, self.menu.ptr_y, self.menu.wptr) = (x, y, true);
                    redraw = true;
                }
            }
            if let Some(p) = self.win_ptr() {
                let before = win.sel;
                ans = win.mouse(p.x, p.y, p.moved, p.press);
                redraw |= win.sel != before;
            }
            while ans == shell::askwin::Answer::Pending
                && let Some(code) = mk.poll_raw(l.env.t, l.usbio.as_mut())
            {
                let before = win.sel;
                ans = win.key(code);
                redraw |= win.sel != before;
            }
            self.live_wait_mk(l, &mut mk);
        }
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        ans
    }

    /// 창에서 USB 답을 기다리는 일. 넘겨받은 USB(IO 코어)면 기다리는 동안에도 MSX 와 소리가 돈다.
    /// 펌웨어 USB(나눠 줄 코어가 없는 길)면 소리를 비우고 그동안만 멈춘다. USB 가 없으면 `None`
    fn usb_job<R>(
        &mut self,
        env: &mut FrameEnv<'_>,
        usbio: &mut Option<io_boot::Storage>,
        body: impl FnOnce(&mut dyn usbmenu::Vol) -> R,
    ) -> Option<R> {
        let Some(st) = usbio.as_mut() else {
            let f = self.link.fwv.as_deref_mut()?;
            return Some(blocking(
                &mut self.sd.dev,
                &mut self.pace,
                &mut self.perf,
                || body(f),
            ));
        };
        let mut tick = |st: &mut dyn usbmenu::Vol, _: &mut [u32]| {
            if self.frame_due() {
                self.live_tick(env, st.storage(), None);
            }
            None
        };
        let r = usbmenu::while_waiting(&mut tick, || body(st));
        // 기계를 못 돌린 긴 구간(큰 저장의 모음 버퍼 채우기 등)이 있었으면 멈춘 시간으로 적는다 (소리 지연이 늘지 않게)
        let now = hal::time::tsc();
        let behind = now.saturating_sub(self.pace.target);
        if behind > self.pace.frame_tsc * 2 {
            self.pace.target = now;
            self.pace.paused += behind;
            self.perf.resume(now);
        }
        Some(r)
    }

    /// 도구 창의 USB 일 ([`App::usb_job`] — 기다리는 동안에도 MSX 가 돈다). USB 가 없으면 모든 일이 실패하는 길로
    fn tool_job<R>(
        &mut self,
        env: &mut FrameEnv<'_>,
        usbio: &mut Option<io_boot::Storage>,
        scratch: &mut [u8],
        lens: (usize, usize),
        body: impl FnOnce(&mut dyn shell::toolwin::ToolHost) -> R,
    ) -> R {
        let tsc_hz = env.tsc_hz;
        let busy = media_in_use(&self.link.hard, &self.link.disk_sync, lens.0, lens.1);
        let mut ejected = self.link.usb_ejected;
        let r = if usbio.is_none() && self.link.fwv.is_none() {
            with_tool_host(None, tsc_hz, scratch, busy, &mut ejected, body)
        } else {
            let e = &mut ejected;
            self.usb_job(env, usbio, |v| {
                with_tool_host(Some(v), tsc_hz, scratch, busy, e, body)
            })
            .expect("USB 가 있는 길")
        };
        self.link.usb_ejected = ejected;
        r
    }

    /// 속성 창 "MSX 기종" 줄의 ←/→ (9.0.23 `mach_step`): 이름 차례로 켤 수 있는 다음 기종의 이름. 없으면 `None`
    fn machine_step<'s>(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        store: &'s mut [shell::machwin::Entry],
        scratch: &mut [u8],
        current: &str,
        dir: i8,
    ) -> Option<&'s str> {
        let mut win = shell::machwin::MachWin::new(store, current);
        self.machine_list(l, scratch, &mut win);
        let mut k = 1;
        while let Some(i) = win.step_at(dir, k) {
            self.machine_check_one(l, scratch, &mut win, i);
            if win.ok(i) {
                return Some(win.into_name(i));
            }
            k += 1;
        }
        None
    }

    /// 부팅 USB 의 `Machines` 폴더를 창에 넣는다
    fn machine_list(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        scratch: &mut [u8],
        win: &mut shell::machwin::MachWin<'_>,
    ) {
        let tsc_hz = l.env.tsc_hz;
        self.usb_job(&mut l.env, &mut *l.usbio, |v| {
            let back = v.vol_cur();
            v.vol_select(0);
            if let Some(n) = v.list(tsc_hz, "Machines", &mut scratch[..]) {
                for e in io_svc::dirent::entries(&scratch[..n.min(scratch.len())]) {
                    if e.kind == io_svc::dirent::Kind::Dir {
                        win.add(e.name);
                    }
                }
            }
            v.vol_select(back);
        });
    }

    /// 기종 칸 `i` 가 켤 수 있는지 검사 하나 (9.0.23 `mach_check` → `machine_check`)
    fn machine_check_one(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        scratch: &mut [u8],
        win: &mut shell::machwin::MachWin<'_>,
        i: usize,
    ) {
        let tsc_hz = l.env.tsc_hz;
        let mut miss = [0u8; 72];
        let nm = win.name(i);
        let done = self.usb_job(&mut l.env, &mut *l.usbio, |v| {
            let back = v.vol_cur();
            v.vol_select(0);
            // 앞 절반 = config.ini, 뒤 절반 = 읽기 작업 칸
            let (cfg, work) = scratch.split_at_mut(scratch.len() / 2);
            let v = core::cell::RefCell::new((v, work));
            let mut read = |p: &str, b: &mut [u8]| {
                let (v, w) = &mut *v.borrow_mut();
                usbmenu::read_path(&mut **v, tsc_hz, w, p, b)
            };
            let mut exists = |p: &str| {
                let (v, w) = &mut *v.borrow_mut();
                usbmenu::size_path(&mut **v, tsc_hz, w, p).is_some()
            };
            let n = cfg.len().min(16384);
            let r = shell::menu::machine_check(
                nm,
                ieq(nm, FALLBACK_MACHINE),
                &mut cfg[..n],
                &mut read,
                &mut exists,
                &mut miss,
            );
            v.into_inner().0.vol_select(back);
            (
                match r.0 {
                    shell::menu::MachCheck::Ok => shell::machwin::ST_OK,
                    shell::menu::MachCheck::NoBios => shell::machwin::ST_NO_BIOS,
                    shell::menu::MachCheck::Vdp => shell::machwin::ST_VDP,
                    shell::menu::MachCheck::Cfg => shell::machwin::ST_CFG,
                },
                r.1,
            )
        });
        let (st, mn) = done.unwrap_or((shell::machwin::ST_CFG, 0));
        win.set_check(i, st, &miss[..mn]);
    }

    /// 기종 고르기 창 (9.0.23 `open_machines`·`machines_key`, 창은 `shell::machwin`): 부팅 USB 의 `Machines` 폴더를 읽어 보이고, 보이는 줄은 프레임마다 몇 개씩
    /// 켤 수 있는지 검사한다 (9.0.23 `fe_frame`). 켤 기종을 고르면 그 이름, Esc 면 `None`. 창이 떠 있어도 기계·소리는 돈다
    fn machine_window<'s>(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        store: &'s mut [shell::machwin::Entry],
        scratch: &mut [u8],
        current: &str,
    ) -> Option<&'s str> {
        use shell::machwin::MachEvent;
        let t = l.env.t;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let mut win = shell::machwin::MachWin::new(store, current);
        self.machine_list(l, scratch, &mut win);
        win.open();
        let mut mk = MenuKeys { topic: shell::scrhelp::MACHINE, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All); // 단축키를 창보다 먼저 (9.0.23 key_event)
        let sc = (self.disp.mn.h / 540).max(1);
        let mut shift = [false; 2];
        let mut redraw = true;
        // 속성 창에서 열렸으면: 속성 창을 뒤에 그대로 그리고 그 기종 칸 바로 아래에 팝업으로
        let mut hold = self.menu.props_hold.take();
        let anchor = hold
            .as_ref()
            .map(|(w, _)| (w.mach_at.0, w.mach_at.1 + 4 * sc));
        self.win_open(t);
        self.disp.live_dirty = None;
        let picked = 'open: loop {
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| {
                    if let Some((pw, pv)) = hold.as_mut() {
                        shell::browse_ui::popup_anchor(None);
                        pw.draw(cv, &font::SMALL, sc, pv, current, "");
                        shell::browse_ui::popup_anchor(anchor);
                    }
                    win.draw(cv, &font::SMALL, sc)
                });
            }
            // 보이는 줄 가운데 아직 검사 안 한 것을 프레임마다 몇 개씩
            for _ in 0..3 {
                let Some(i) = win.pending() else { break };
                self.machine_check_one(l, &mut scratch[..], &mut win, i);
                redraw = true;
            }
            let (ev, n) = mk.poll_ev(t, l.usbio.as_mut());
            let mut out = MachEvent::Stay;
            for &(k, down) in &ev[..n] {
                if k == 0x2A || k == 0x36 {
                    shift[usize::from(k == 0x36)] = down;
                } else if down && out == MachEvent::Stay {
                    if (k == 0x1C || k == 0x9C)
                        && let Some(i) = win.selected()
                        && win.pending() == Some(i)
                    {
                        self.machine_check_one(l, &mut scratch[..], &mut win, i);
                    }
                    out = win.key(k, shift[0] || shift[1]);
                    redraw = true;
                }
            }
            if out == MachEvent::Stay
                && let Some(p) = self.win_ptr()
            {
                out = win.mouse(&p);
                redraw = true;
            }
            if self.menu.hot_from(&mut mk, Some(Act::MachineSel), false) {
                break 'open None;
            }
            match out {
                MachEvent::Pick(i) => break 'open Some(i),
                MachEvent::Close => break 'open None,
                MachEvent::Stay => {}
            }
            self.live_wait_mk(l, &mut mk);
        };
        if hold.is_some() {
            shell::browse_ui::popup_anchor(None);
        }
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        picked.map(|i| win.into_name(i))
    }

    /// 언어 · 글꼴 창 (9.0.23 `open_langwin`, 창은 `shell::langwin`): 고르면 바로 바뀌고 설정(`Language`·`Font`)에 남는다. 창이 떠 있어도 기계·소리는 돈다
    /// 슬롯에 꽂힌 것의 모양 (바뀌었는지 보는 값, 빈 슬롯 = 0)
    fn slot_sig(&self, n: usize) -> u32 {
        let Some(c) = self.m.dev.slots.carts.get(n).and_then(Option::as_ref) else {
            return 0;
        };
        let path = self.cs.sram_rom.get(n).map_or(&[][..], |r| &r.0[..r.1]);
        let kind = self.cs.specials.present_kinds(&self.m)[n]; // 특수 카트리지는 롬 이름이 없어 종류도 섞음
        path.iter().fold(
            0x811C_9DC5u32 ^ c.mapper as u32 ^ (kind as u32) << 8,
            |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193),
        ) | 1
    }

    /// 지금 기계의 슬롯과 꽂힌 것으로 만든 슬롯 창
    fn slot_win(&self) -> shell::slotwin::SlotWin {
        use shell::slotwin::{Slot, SlotWin};
        let mut list = [Slot::default(); shell::slotwin::MAX];
        let mut count = 0;
        let lang = shell::lang::get();
        // 보이는 차례 = 기본 슬롯·서브슬롯 차례
        let mut order: [usize; msx::CART_SLOTS] = core::array::from_fn(|n| n);
        order.sort_unstable_by_key(|&n| self.m.dev.slots.cart_at[n]);
        for n in order {
            let Some((ps, ss)) = self.m.dev.slots.cart_at[n] else {
                continue;
            };
            let sub = self.m.mem.subslotted.get(ps).copied().unwrap_or(false);
            let s = &mut list[count];
            s.n = n as u8;
            let mut lb = [0u8; 40];
            let k = shell::menubar::slot_label(Some((ps, ss)), sub, lang, &mut lb);
            s.label.push(core::str::from_utf8(&lb[..k]).unwrap_or("?"));
            if let Some(c) = self.m.dev.slots.carts[n].as_ref() {
                s.present = true;
                // 메뉴와 같은 이름: 특수 카트리지 = 그 이름, 롬 = 파일 이름. 둘 다 없으면 방식 이름
                let kinds = self.cs.specials.present_kinds(&self.m);
                let kind = if kinds[n] >= 0 {
                    kinds[n]
                } else if self.cs.sram_special[n] {
                    self.cs.boot_sp[n]
                } else {
                    -1
                };
                let path = core::str::from_utf8(&self.cs.sram_rom[n].0[..self.cs.sram_rom[n].1])
                    .unwrap_or("");
                let base = shell::mediactl::split_path(path).1;
                s.name
                    .push(match msx_core::spcat::by_kind(i32::from(kind)) {
                        Some(sp) if kind >= 0 => sp.name,
                        _ if !base.is_empty() => base,
                        _ => c.mapper.name(),
                    });
            }
            count += 1;
        }
        let mut win = SlotWin::new(&list[..count]);
        for i in 0..shell::slotwin::RECENT {
            let Some((path, name)) = self.cur.recent.get(0, i) else {
                break;
            };
            win.add_recent(if name.is_empty() {
                path.rsplit(['/', '\\']).next().unwrap_or(path)
            } else {
                name
            });
        }
        win
    }

    /// 디스크 창을 탐색기 뒤에 깔 밑그림으로 (묶음 장 수는 읽지 않고 한 장으로 — 파일 읽기 없음)
    fn disk_win_back(&self, lens: (usize, usize), d: u8) -> shell::diskwin::DiskWin {
        use shell::diskwin::{DiskWin, Drive};
        let count = if self.m.dev.media.fdc_kind != 0 {
            self.m.dev.media.fdc.ndrives.clamp(1, 2) as usize
        } else {
            0
        };
        let mut list = [Drive::default(); shell::diskwin::MAX];
        for (i, s) in list.iter_mut().enumerate().take(count) {
            let len = if i == 0 { lens.0 } else { lens.1 }.min(io_svc::PATH_MAX);
            let name = if i == 0 {
                &self.cs.pick_name[..len]
            } else {
                &self.cs.pick_name_b[..len]
            };
            *s = Drive {
                n: i as u8,
                present: len > 0,
                wp: self.m.dev.media.fdc.drv[i].wp,
                set: (1, 1),
                ..Drive::default()
            };
            if len > 0 {
                s.name
                    .push(shell::mediactl::split_path(core::str::from_utf8(name).unwrap_or("")).1);
            }
        }
        let mut win = DiskWin::new(&list[..count]);
        for i in 0..shell::diskwin::RECENT {
            let Some((path, name)) = self.cur.recent.get(1, i) else {
                break;
            };
            win.add_recent(if name.is_empty() {
                path.rsplit(['/', '\\']).next().unwrap_or(path)
            } else {
                name
            });
        }
        win.focus(d, false);
        win.behind = true;
        win
    }

    /// 카트리지 슬롯 창 (`shell::slotwin`): MSX 를 돌리면서 슬롯을 고른다. 돌려줌 = 밖에서 할 일과 슬롯 번호 (`None` = 닫음)
    fn slot_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        back: Option<(u8, u32)>,
        env: &MbEnv,
        picked: &mut Option<Act>,
    ) -> Option<(shell::slotwin::Event, u8)> {
        use shell::slotwin::Event;
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let mut win = self.slot_win();
        if let Some((n, old)) = back {
            let now = self.slot_sig(usize::from(n));
            win.focus(n, now != old);
        }
        let mut mk = MenuKeys { topic: shell::scrhelp::SLOT, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All); // 단축키를 창보다 먼저 (9.0.23 key_event)
        let sc = (self.disp.mn.h / 540).max(1);
        let start = hal::time::tsc();
        let mut redraw = true;
        // 특수 카트리지 목록: 고른 슬롯 위에 (메뉴의 목록을 그대로, 레일 없이)
        let mut special: Option<(shell::menubar::MenuBar, u8)> = None;
        let sps = (self.disp.mn.h / 540).max(1);
        self.win_open(t);
        self.disp.live_dirty = None;
        let out = loop {
            let (moved, mut ev) = win.step((hal::time::tsc() - start) / (tsc_hz / 1000).max(1));
            redraw |= moved;
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| {
                    let r = win.draw(cv);
                    if let Some((m, _)) = &special {
                        m.draw(cv, &font::SMALL, sps, env);
                        return (0, 0, cv.w, cv.h);
                    }
                    r
                });
            }
            let (keys, n) = mk.poll_ev(t, l.usbio.as_mut());
            let mut sp_ev = shell::menubar::Ev::None;
            for &(k, down) in &keys[..n] {
                if let Some((m, _)) = special.as_mut() {
                    use overlay::Key as K;
                    let key = match k & 0x7F {
                        0x01 => Some(K::Esc),
                        0x1C => Some(K::Enter),
                        0x48 => Some(K::Up),
                        0x50 => Some(K::Down),
                        0x4B => Some(K::Left),
                        0x4D => Some(K::Right),
                        _ => None,
                    };
                    if down
                        && sp_ev == shell::menubar::Ev::None
                        && let Some(key) = key
                    {
                        sp_ev = m.key(key, env);
                        redraw = true;
                    }
                } else if down && ev == Event::None {
                    ev = win.key(k);
                    redraw = true;
                }
            }
            let before = (self.menu.ptr_x, self.menu.ptr_y);
            if ev == Event::None
                && let Some(p) = self.win_ptr()
            {
                // 창 밖에 남는 포인터 자국은 MSX 화면을 다시 그려 지움
                let (x, y, w, h) = win.win;
                if before.0 < x as i32
                    || before.1 < y as i32
                    || before.0 + 32 >= (x + w) as i32
                    || before.1 + 48 >= (y + h) as i32
                {
                    self.disp.scr.invalidate();
                }
                match special.as_mut() {
                    Some((m, _)) => {
                        if sp_ev == shell::menubar::Ev::None
                            && (p.moved || p.press != 0 || p.wheel != 0)
                        {
                            sp_ev = m.mouse(
                                p.x,
                                p.y,
                                p.press,
                                p.wheel,
                                &font::SMALL,
                                sps,
                                self.disp.mn.w,
                                self.disp.mn.h,
                                env,
                            );
                        }
                    }
                    None => ev = win.mouse(&p),
                }
                redraw = true;
            }
            if let Some((_, slot)) = special {
                match sp_ev {
                    shell::menubar::Ev::Act(a) => {
                        *picked = Some(a);
                        break Some((Event::Special(slot), slot));
                    }
                    shell::menubar::Ev::Close => special = None,
                    shell::menubar::Ev::Missing(_) => {
                        special = None;
                        win.note = shell::browse_ui::pick(
                            "롬 파일이 없습니다",
                            "ROM file is missing",
                            "ROMファイルがありません",
                        );
                    }
                    shell::menubar::Ev::None => {}
                }
                if sp_ev != shell::menubar::Ev::None {
                    redraw = true;
                    self.disp.scr.invalidate(); // 창 밖에 남는 목록 자국을 지움
                }
            }
            if self.menu.hot_from(&mut mk, Some(Act::Slots), true) {
                break None;
            }
            match ev {
                Event::None => {}
                Event::Close => break None,
                // 목록이 있으면 창 안에서 풀다운이 열리므로 여기 오는 것은 목록이 빈 때뿐
                Event::Recent(_) => {
                    win.note = shell::browse_ui::pick(
                        "최근 파일이 없습니다",
                        "No recent files",
                        "最近のファイルはありません",
                    );
                    redraw = true;
                }
                Event::Special(n) => {
                    let mut m = self.menu.mem;
                    m.open_only(
                        shell::menubar::Menu::Special(n, msx_core::spcat::SPG_ROOT),
                        env,
                    );
                    m.at = Some(win.anchor());
                    special = Some((m, n));
                    redraw = true;
                }
                Event::Insert(n) | Event::Eject(n) | Event::Pick(n, _) | Event::Run(n) => {
                    break Some((ev, n));
                }
            }
            self.live_wait_mk(l, &mut mk);
        };
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        out
    }

    /// 드라이브 `d` 에 든 디스크의 모양 (바뀌었는지 보는 값, 빈 드라이브 = 0) — `len` = 그 드라이브 경로 길이
    fn disk_sig(&self, d: usize, len: usize) -> u32 {
        let len = len.min(io_svc::PATH_MAX);
        if len == 0 {
            return 0;
        }
        let p = if d == 0 {
            &self.cs.pick_name[..len]
        } else {
            &self.cs.pick_name_b[..len]
        };
        p.iter().fold(0x811C_9DC5u32, |h, &b| {
            (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
        }) | 1
    }

    /// 디스크 `path` 가 묶음의 몇째·모두 몇 장인가 — 그 폴더 목록을 읽어 (`shell::mediactl::disk_set`, 묶음이 아니거나 못 읽으면 (1, 1))
    fn disk_set_of(&mut self, l: &mut LiveLoc<'_, '_>, path: &str, scratch: &mut [u8]) -> (u8, u8) {
        let tsc_hz = l.env.tsc_hz;
        let (dir, cur) = shell::mediactl::split_path(path);
        let Some(v) = vol_of(&mut *l.usbio, &mut self.link.fwv) else {
            return (1, 1);
        };
        match blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
            v.list(tsc_hz, dir, &mut scratch[..])
        }) {
            Some(n) => shell::mediactl::disk_set(&scratch[..n.min(scratch.len())], cur),
            None => (1, 1),
        }
    }

    /// 디스크 창 (`shell::diskwin`): MSX 를 돌리면서 드라이브 A·B 와 가운데 디스크 보관함. 돌려줌 = 밖에서 할 일과 드라이브 번호 (`None` = 닫음).
    /// `lens` = 드라이브 A·B 경로 길이, `back` = 탐색기·꺼내기·최근에서 돌아옴 `(드라이브, 떠날 때의 모양)` — 달라졌으면 넣는 움직임,
    /// `next` = 다음 디스크로 바꾸고 돌아옴 (새 장이 보관함에서 나와 들어가는 데부터)
    fn disk_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        lens: (usize, usize),
        back: Option<(u8, u32)>,
        next: Option<u8>,
        scratch: &mut [u8],
    ) -> Option<(shell::diskwin::Event, u8)> {
        use shell::diskwin::{DiskWin, Drive, Event};
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let count = if self.m.dev.media.fdc_kind != 0 {
            self.m.dev.media.fdc.ndrives.clamp(1, 2) as usize
        } else {
            0
        };
        let mut list = [Drive::default(); shell::diskwin::MAX];
        for d in 0..count {
            let len = if d == 0 { lens.0 } else { lens.1 }.min(io_svc::PATH_MAX);
            let mut pb = [0u8; io_svc::PATH_MAX];
            pb[..len].copy_from_slice(if d == 0 {
                &self.cs.pick_name[..len]
            } else {
                &self.cs.pick_name_b[..len]
            });
            let path = core::str::from_utf8(&pb[..len]).unwrap_or("");
            let mut s = Drive {
                n: d as u8,
                present: len > 0,
                wp: self.m.dev.media.fdc.drv[d].wp,
                set: (1, 1),
                ..Drive::default()
            };
            if s.present {
                s.name.push(shell::mediactl::split_path(path).1);
                s.set = self.disk_set_of(l, path, scratch); // 묶음이면 가운데 보관함이 그 장 수만큼의 묶음 상자
            }
            list[d] = s;
        }
        let mut win = DiskWin::new(&list[..count]);
        for i in 0..shell::diskwin::RECENT {
            let Some((path, name)) = self.cur.recent.get(1, i) else {
                break;
            };
            win.add_recent(if name.is_empty() {
                path.rsplit(['/', '\\']).next().unwrap_or(path)
            } else {
                name
            });
        }
        if let Some(d) = next {
            win.resume_next(d);
        } else if let Some((d, old)) = back {
            let len = if d == 0 { lens.0 } else { lens.1 };
            win.focus(d, self.disk_sig(usize::from(d), len) != old);
        }
        let mut mk = MenuKeys { topic: shell::scrhelp::DISK, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All); // 단축키를 창보다 먼저 (9.0.23 key_event)
        let sc = (self.disp.mn.h / 540).max(1);
        let start = hal::time::tsc();
        let mut redraw = true;
        self.win_open(t);
        self.disp.live_dirty = None;
        let out = loop {
            let (moved, mut ev) = win.step((hal::time::tsc() - start) / (tsc_hz / 1000).max(1));
            redraw |= moved;
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| win.draw(cv));
            }
            let (keys, n) = mk.poll_ev(t, l.usbio.as_mut());
            for &(k, down) in &keys[..n] {
                if down && ev == Event::None {
                    ev = win.key(k);
                    redraw = true;
                }
            }
            let before = (self.menu.ptr_x, self.menu.ptr_y);
            if ev == Event::None
                && let Some(p) = self.win_ptr()
            {
                // 창 밖에 남는 포인터 자국은 MSX 화면을 다시 그려 지움
                let (x, y, w, h) = win.win;
                if before.0 < x as i32
                    || before.1 < y as i32
                    || before.0 + 32 >= (x + w) as i32
                    || before.1 + 48 >= (y + h) as i32
                {
                    self.disp.scr.invalidate();
                }
                ev = win.mouse(&p);
                redraw = true;
            }
            if mk.hot_act.is_some() && self.menu.snap.is_none() {
                self.menu.snap = self.menu.disk_menu.take(); // 단축키 일이 끝나면 이 창으로, 거기서 Esc = 이 창을 연 메뉴
            }
            if self.menu.hot_from(&mut mk, Some(Act::Disks), false) {
                break None;
            }
            match ev {
                Event::None => {}
                Event::Close => break None,
                // 목록이 있으면 창 안에서 풀다운이 열리므로 여기 오는 것은 목록이 빈 때뿐
                Event::Recent(_) => {
                    win.note = shell::browse_ui::pick(
                        "최근 파일이 없습니다",
                        "No recent files",
                        "最近のファイルはありません",
                    );
                    redraw = true;
                }
                // 쓰기 보호는 창 안에서 바로 (9.0.23 A_DISKx_WP)
                Event::Wp(d) => {
                    let d = usize::from(d) & 1;
                    let v = &mut self.m.dev.media.fdc.drv[d];
                    v.wp = !v.wp;
                    list[d].wp = v.wp;
                    win.update(list[d]);
                    redraw = true;
                }
                Event::Insert(d)
                | Event::Eject(d)
                | Event::Next(d)
                | Event::Pick(d, _)
                | Event::Run(d) => break Some((ev, d)),
            }
            self.live_wait_mk(l, &mut mk);
        };
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        out
    }

    /// 하드 디스크 창이 보여 줄 모든 칸의 지금 상태: 이미지 하드 마스터·슬레이브(`hard`·`hd2` = 이미지 경로)와 가상 하드 폴더 C~H
    fn hard_state(
        &self,
        hard: &str,
        hd2: &str,
        ini: &Settings,
        write_ok: bool,
    ) -> shell::hardwin::State {
        use shell::hardwin::{IMG_N, State, VHD_N};
        let mut st = State {
            write_ok,
            sunrise: self.m.dev.vhd_ide_on(),
            ..State::default()
        };
        fn base(p: &str) -> &str {
            shell::mediactl::split_path(p).1
        }
        st.unit[0].present = self.link.hard.is_some() || self.link.bhd.is_some();
        if st.unit[0].present {
            st.unit[0].name.push(base(hard));
            st.unit[0].path.push(hard);
        }
        st.unit[1].present = !hd2.is_empty();
        if st.unit[1].present {
            st.unit[1].name.push(base(hd2));
            st.unit[1].path.push(hd2);
        }
        for i in 0..IMG_N {
            st.unit[i].mib = self.m.dev.media.ide.dev[i].sectors() / 2048; // 512 바이트 × 2048 = 1 MiB
            let (kind, nx) = self.menu.hard_dos[i];
            st.unit[i].dos = if nx > 0 { 10 + nx } else { kind }; // 넣을 때 읽어 둔 안 DOS (kind 1 = DOS2, 2 = DOS1)
        }
        for i in 0..VHD_N {
            // 실제로 올라온 칸만 "연결됨" (카트리지가 없거나 마운트에 실패하면 빈 칸)
            if let Some(d) = ini.vhd_dir(i)
                && self.m.dev.vhd_up(i)
            {
                st.unit[IMG_N + i].present = true;
                st.unit[IMG_N + i].name.push(base(d));
                st.unit[IMG_N + i].path.push(d);
                // IDE (Sunrise) 판은 마운트한 크기(첫째 32 MB 이하)를 보임
                st.unit[IMG_N + i].mib = match self.m.dev.vhd_geometry(i) {
                    Some(_) if self.m.dev.vhd_ide_on() => self.m.dev.vhd_total(i) / 2048,
                    _ => u32::from(ini.vhd_size[i].0),
                };
            }
        }
        st.img_on = st.unit[0].present || st.unit[1].present;
        st.vhd_any = (0..VHD_N).any(|i| st.unit[IMG_N + i].present);
        st
    }

    /// 하드 디스크 창 (`shell::hardwin`): 이미지 하드 랙 2개 · 가상 하드 서랍 6개. 돌려줌 = 밖에서 할 일 (`None` = 닫음).
    /// `back` = 파일 고르기·꺼내기에서 돌아옴 `(칸, 떠날 때의 모양)` — 달라졌으면 넣는 움직임
    fn hard_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        st: shell::hardwin::State,
        back: Option<(u8, u32)>,
    ) -> Option<shell::hardwin::Event> {
        use shell::hardwin::{Event, HardWin};
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let mut win = HardWin::new(&st);
        if let Some((n, old)) = back {
            win.focus(n, st.sig() != old);
        }
        let mut mk = MenuKeys { topic: shell::scrhelp::HARD, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All);
        let sc = (self.disp.mn.h / 540).max(1);
        let start = hal::time::tsc();
        let mut redraw = true;
        self.win_open(t);
        self.disp.live_dirty = None;
        let out = loop {
            let (moved, mut ev) = win.step((hal::time::tsc() - start) / (tsc_hz / 1000).max(1));
            redraw |= moved;
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| win.draw(cv));
            }
            let (keys, n) = mk.poll_ev(t, l.usbio.as_mut());
            for &(k, down) in &keys[..n] {
                if down && ev == Event::None {
                    let kd = self.hid.kb.key_down();
                    ev = win.key_with(k, kd[0x2A] || kd[0x36]); // Shift+F5 = 디스켓으로 부팅
                    redraw = true;
                }
            }
            let before = (self.menu.ptr_x, self.menu.ptr_y);
            if ev == Event::None
                && let Some(p) = self.win_ptr()
            {
                let (x, y, w, h) = win.win;
                if before.0 < x as i32
                    || before.1 < y as i32
                    || before.0 + 32 >= (x + w) as i32
                    || before.1 + 48 >= (y + h) as i32
                {
                    self.disp.scr.invalidate();
                }
                ev = win.mouse(&p);
                redraw = true;
            }
            if mk.hot_act.is_some() && self.menu.snap.is_none() {
                self.menu.snap = self.menu.hard_menu.take();
            }
            if self.menu.hot_from(&mut mk, Some(Act::HardWin), false) {
                break None;
            }
            match ev {
                Event::None => {}
                Event::Close => break None,
                _ => break Some(ev),
            }
            self.live_wait_mk(l, &mut mk);
        };
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        out
    }

    /// 카세트 창에 알려 줄 지금 테이프 상태 (넣은 테이프·위치·모터·최근 테이프)
    fn tape_state(&self) -> shell::tapewin::State {
        use shell::tapewin::{RECENT, State};
        let tp = &self.m.dev.io.tape;
        let mut st = State {
            present: tp.loaded(),
            ..State::default()
        };
        if st.present && self.cs.tape_name.1 > 0 {
            let p = core::str::from_utf8(&self.cs.tape_name.0[..self.cs.tape_name.1]).unwrap_or("");
            st.name.push(shell::mediactl::split_path(p).1);
        }
        st.size_kb = (tp.size() / 1024) as u32;
        st.pos_kb = (tp.pos() / 1024) as u32;
        st.motor = st.present && tp.motor();
        for i in 0..RECENT {
            let Some((path, name)) = self.cur.recent.get(2, i) else {
                break;
            };
            st.recent[i].push(if name.is_empty() {
                shell::recent::base(path)
            } else {
                name
            });
            st.recent_n = i + 1;
        }
        st
    }

    /// 카세트 창 (`shell::tapewin`): 최근 테이프 꽂이 + 카세트 녹음기. 꺼내기·되감기·빨리감기·새 테이프는 창에 머문 채 하고,
    /// 돌려줌 = 밖에서 할 일 (탐색기 열기·최근 테이프 넣기, `None` = 닫음). `back` = 탐색기·최근에서 돌아옴 `(떠날 때의 테이프 모양)` — 달라졌으면 넣는 움직임
    fn tape_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        back: Option<u32>,
    ) -> Option<shell::tapewin::Event> {
        use shell::tapewin::{Event, TapeWin};
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let mut win = TapeWin::new(&self.tape_state());
        if back.is_some_and(|old| self.tape_state().sig() != old) {
            win.inserted();
        }
        let mut mk = MenuKeys { topic: shell::scrhelp::TAPE, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All);
        let sc = (self.disp.mn.h / 540).max(1);
        let start = hal::time::tsc();
        let mut redraw = true;
        self.win_open(t);
        self.disp.live_dirty = None;
        let out = loop {
            let (moved, mut ev) = win.step((hal::time::tsc() - start) / (tsc_hz / 1000).max(1));
            redraw |= moved;
            redraw |= win.update(&self.tape_state()); // 모터·위치가 바뀌면 릴·숫자만 다시 그림
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| win.draw(cv));
            }
            let (keys, n) = mk.poll_ev(t, l.usbio.as_mut());
            for &(k, down) in &keys[..n] {
                if down && ev == Event::None {
                    ev = win.key(k);
                    redraw = true;
                }
            }
            let before = (self.menu.ptr_x, self.menu.ptr_y);
            if ev == Event::None
                && let Some(p) = self.win_ptr()
            {
                let (x, y, w, h) = win.win;
                if before.0 < x as i32
                    || before.1 < y as i32
                    || before.0 + 32 >= (x + w) as i32
                    || before.1 + 48 >= (y + h) as i32
                {
                    self.disp.scr.invalidate();
                }
                ev = win.mouse(&p);
                redraw = true;
            }
            if self.menu.hot_from(&mut mk, Some(Act::TapeWin), false) {
                break None;
            }
            match ev {
                Event::None => {}
                Event::Close => break None,
                Event::Insert | Event::Pick(_) | Event::Loaded => break Some(ev),
                Event::Eject => {
                    self.m.dev.io.tape.insert(None, 0); // 녹음한 것은 메모리에만 (이 판은 테이프를 USB 에 되쓰지 않음)
                    self.cs.tape_name.1 = 0;
                    self.disp.toast.f(S::MbTapeOut, format_args!(""));
                    redraw = true;
                }
                Event::Rewind => {
                    if self.m.dev.io.tape.loaded() {
                        self.m.dev.io.tape.rewind();
                        self.disp.toast.f(S::MbTapeRew, format_args!(""));
                    }
                    redraw = true;
                }
                Event::Fwd => {
                    // 다음 파일 머리로 (더 없으면 끝으로)
                    let mut f =
                        [msx_core::tape::TapeFile::default(); msx_core::tape::TAPE_FILES_MAX];
                    let n = self.m.dev.io.tape.scan(&mut f);
                    let pos = self.m.dev.io.tape.pos();
                    let to = f[..n]
                        .iter()
                        .map(|x| x.pos as usize)
                        .find(|&p| p > pos)
                        .unwrap_or(self.m.dev.io.tape.size());
                    self.m.dev.io.tape.seek(to);
                    redraw = true;
                }
                Event::New => {
                    // 9.0.23 tape_new: 빈 테이프 1 MiB (이 판은 메모리에만)
                    if let Some(buf) = hal::uefi::alloc_pages(t, 1 << 20, false) {
                        self.m.dev.io.tape.insert(Some(buf), 0);
                        self.cs.tape_name.1 = 0;
                        self.disp.toast.f(S::MbTapeBlank, format_args!(""));
                        win.update(&self.tape_state());
                        win.inserted();
                    } else {
                        self.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                    redraw = true;
                }
            }
            self.live_wait_mk(l, &mut mk);
        };
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        out
    }

    fn lang_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        fonts: &mut usbart::FontCache,
        scratch: &mut [u8],
    ) {
        use shell::langwin::LangEvent;
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let mut win = shell::langwin::LangWin::new();
        if let Some(v) = vol_of(&mut *l.usbio, &mut self.link.fwv) {
            let back = v.vol_cur();
            v.vol_select(0);
            if let Some(n) = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                v.list(tsc_hz, "fonts", &mut scratch[..])
            }) {
                for e in io_svc::dirent::entries(&scratch[..n.min(scratch.len())]) {
                    if e.kind == io_svc::dirent::Kind::File {
                        win.add_font(e.name);
                    }
                }
            }
            v.vol_select(back);
        }
        win.set_current(self.cur.font.file());
        let mut mk = MenuKeys { topic: shell::scrhelp::LANG, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All); // 단축키를 창보다 먼저 (9.0.23 key_event)
        let sc = (self.disp.mn.h / 540).max(1);
        let mut redraw = true;
        self.win_open(t);
        self.disp.live_dirty = None;
        loop {
            if core::mem::take(&mut redraw) || core::mem::take(&mut self.disp.live_redraw) {
                let ptr =
                    self.menu
                        .wptr
                        .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
                self.disp.paint(t, ptr, |cv| win.draw(cv, &font::SMALL, sc));
            }
            let (ev, n) = mk.poll_ev(t, l.usbio.as_mut());
            let mut out = LangEvent::Stay;
            for &(k, down) in &ev[..n] {
                if down && out == LangEvent::Stay {
                    out = win.key(k);
                    redraw = true;
                }
            }
            if out == LangEvent::Stay
                && let Some(p) = self.win_ptr()
            {
                out = win.mouse(&p);
                redraw = true;
            }
            if self.menu.hot_from(&mut mk, Some(Act::LangWin), false) {
                break;
            }
            match out {
                LangEvent::Close => break,
                LangEvent::Lang(x) => {
                    lang::set(x);
                    self.cur.language = Some(x);
                    redraw = true;
                }
                LangEvent::Font(i) => {
                    let name = win.font(i);
                    self.cur.font = font::FontPref::parse(if name.is_empty() { "-" } else { name });
                    if !fonts.apply(
                        t,
                        vol_of(&mut *l.usbio, &mut self.link.fwv),
                        tsc_hz,
                        scratch,
                        name,
                    ) {
                        self.disp.toast.s(match lang::get() {
                            0 => "글꼴 파일을 읽지 못했습니다 (내장 글꼴로 돌아감)",
                            2 => "フォントを読めません (内蔵に戻ります)",
                            _ => "Could not load the font file (back to built-in)",
                        });
                    }
                    redraw = true;
                }
                LangEvent::Stay => {}
            }
            self.live_wait_mk(l, &mut mk);
        }
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
    }

    /// 볼륨을 쓰는 도구 창(파일 관리자·이미지 만들기·USB 안전 제거·USB 전체 용량·인쇄 보기·기종 편집기) 열기:창을 만들어 닫힐 때까지 한 프레임씩 돌리고(`tool_step_vol` + `live_wait`)
    /// 화면·키를 되돌려 놓는다. 돌려주는 값 = 창이 F5(USB 다시 찾기)를 부탁했는가 (닫힌 뒤는 `tool_vol_closed`·`usb_rescan`). `stage`·`scratch` = 도구 작업 칸
    #[allow(clippy::too_many_arguments)]
    fn tool_vol_open(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        stage: &mut [u8],
        scratch: &mut [u8],
        a: Act,
        machine: &str,
        tier: usize,
        korean: bool,
        run: &mut shell::toolwin::Txt<96>,
    ) -> bool {
        let (t, tsc_hz) = (l.env.t, l.env.tsc_hz);
        let lens = l.env.len;
        let (len_a, len_b) = lens;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let (mut fm, mut im, mut ue, mut gr, mut pv, mut me);
        let mut gd = None;
        // 게임 DB 창: 읽어 둔 글을 창에 빌려주고 닫힌 뒤 돌려받음
        let mut db = None;
        let mut game = None;
        if a == Act::GameDb {
            db_clock(t);
            if self.db_load(t, tsc_hz, l.usbio, scratch) {
                db = self.gamedb.take();
            }
            game = (0..msx::CART_SLOTS).find_map(|n| {
                let hex = self.cs.specials.game(n)?;
                let mut name = shell::toolwin::Txt::<160>::new();
                name.push(rom_title(&self.cs.sram_rom[n]));
                Some(shell::gamedbwin::Game {
                    hex,
                    name,
                    tier,
                    sound: db_sounds(&self.m),
                })
            });
            if db.is_none() {
                self.disp.toast.f(S::MbDbFail, format_args!(""));
                return false;
            }
        }
        let win: &mut dyn shell::toolwin::ToolWin = match a {
            Act::GameDb if let Some((buf, len)) = db.as_mut() => {
                let (idx, rest) = stage.split_at_mut(512 << 10);
                gd.insert(shell::gamedbwin::GameDbWin::new(
                    buf,
                    len,
                    idx,
                    &mut rest[..shell::gamedb::MAX],
                    game,
                ))
            }
            Act::DiskCopy => {
                let (il, rest) = stage.split_at_mut(shell::fileman::IMG_MAX);
                let (ir, tmp) = rest.split_at_mut(shell::fileman::IMG_MAX);
                fm = self.tool_job(
                    &mut l.env,
                    &mut *l.usbio,
                    &mut scratch[..],
                    (len_a, len_b),
                    |h| shell::fileman::FileMan::new(il, ir, tmp, h),
                );
                &mut fm
            }
            Act::ImageMake => {
                im = shell::imgmake::ImgMake::new(&mut stage[..]);
                &mut im
            }
            Act::UsbEject => {
                ue = with_tool_host(
                    vol_of(&mut *l.usbio, &mut self.link.fwv),
                    tsc_hz,
                    &mut scratch[..],
                    media_in_use(&self.link.hard, &self.link.disk_sync, len_a, len_b),
                    &mut self.link.usb_ejected,
                    |h| shell::usbtools::UsbEject::new(&*h),
                );
                &mut ue
            }
            Act::MachineEdit => {
                me = with_tool_host(
                    vol_of(&mut *l.usbio, &mut self.link.fwv),
                    tsc_hz,
                    &mut scratch[..],
                    media_in_use(&self.link.hard, &self.link.disk_sync, len_a, len_b),
                    &mut self.link.usb_ejected,
                    |h| {
                        let mut w = shell::medit::MachEdit::new(
                            &mut stage[..shell::medit::WORK + shell::medit::NAMES],
                            h,
                        );
                        w.start_with(machine, h);
                        w
                    },
                );
                &mut me
            }
            Act::PrnView => {
                let live = self.prn.mode != 0 && self.prn.len > 0;
                // 0x80 이상 글자·그래픽·한글 자모는 지금 BIOS 의 8x8 글꼴표(0004h 가 가리키는 곳)로 찍는다
                let mem = &self.m.mem;
                let mut cg = [0u8; 2048];
                let at = u16::from(mem.read_table(4)) | u16::from(mem.read_table(5)) << 8;
                let have = mem.primary & 3 == 0 && mem.read_table(0) == 0xF3 && (0x100..=0x3800).contains(&at);
                if have {
                    for (i, b) in cg.iter_mut().enumerate() {
                        *b = mem.read_table(at + i as u16);
                    }
                }
                pv = shell::prnwin::PrnView::new(
                    &self.prn.buf[..if live {
                        self.prn.len
                    } else {
                        self.prn.pv_last_len
                    }],
                    shell::prnwin::Setup {
                        live,
                        korean,
                        cg: have.then_some(&cg),
                        flags: self.cur.prn_view.unwrap_or(0),
                        sound: self.audio.mixer.ch_vol(msx::Ch::Io) > 0,
                    },
                    &mut stage[..shell::prnwin::VIEW_BYTES],
                );
                &mut pv
            }
            _ => {
                gr = shell::usbtools::UsbGrow::new();
                // 부팅 USB 를 펌웨어가 쥔 길(넘겨받기 꺼짐, 기본)에서만 디스크 전체를 쓸 수 있다
                if l.usbio.is_none() && self.grow_mem.is_none() {
                    self.grow_mem = hal::uefi::alloc_pages(t, growio::MEM_BYTES, false);
                }
                let sizes = if l.usbio.is_none() {
                    self.grow_mem
                        .as_deref_mut()
                        .and_then(|m| growio::query(t, m))
                } else {
                    None
                };
                shell::toolwin::ToolWin::grow_event(
                    &mut gr,
                    if l.usbio.is_some() {
                        // 에뮬레이터가 USB 를 넘겨받은 중: 다음 한 번만 펌웨어 USB 로 켜서 늘린다. 크기를 알면 큰 화면으로 바로
                        match growio::sizes() {
                            Some((p, d)) => shell::toolwin::GrowEv::RestartSizes(p, d),
                            None => shell::toolwin::GrowEv::NeedsRestart,
                        }
                    } else {
                        shell::toolwin::GrowEv::Sizes(sizes)
                    },
                );
                let go = growio::take_start_now();
                bootlog::rec_now(format_args!("usb grow window: taken over {}, sizes {:?}, at boot {:?}, start now {go}", l.usbio.is_some(), sizes, growio::sizes()));
                if go && l.usbio.is_none() {
                    shell::toolwin::ToolWin::grow_event(&mut gr, shell::toolwin::GrowEv::StartNow);
                }
                &mut gr
            }
        };
        let mut mk = MenuKeys { topic: win.help_topic(), ..Default::default() };
        // 단축키를 창보다 먼저 (9.0.23 key_event). 글자를 쓰는 창은 F10 만
        mk.arm(
            self.hid.kb.shortcuts,
            if matches!(a, Act::ImageMake | Act::MachineEdit) {
                shell::keys::HotMode::MenuOnly
            } else {
                shell::keys::HotMode::All
            },
        );
        let sc = (self.disp.mn.h / 540).max(1);
        self.win_open(t);
        self.disp.live_dirty = None;
        let mut redraw = true;
        let mut done = false;
        // 창이 맡긴 파일 복사: 한 번에 하나, MSX 를 돌리면서 프레임마다 한 걸음
        let mut copy: Option<copyjob::Copy> = None;
        // 게임 DB 창: 창을 오래 띄워 두어도 새 항목의 날짜·시각이 맞도록 PC 시계를 30초마다 다시 읽음
        let mut clock_at = hal::time::tsc();
        let mut started_win = false;
        let mut watch_at = 0;
        let mut screen_told = false;
        while !done {
            if a == Act::GameDb
                && hal::time::tsc().wrapping_sub(clock_at) > tsc_hz.saturating_mul(30)
            {
                db_clock(t);
                clock_at = hal::time::tsc();
            }
            if mk.hot_act.is_some() && win.locked() {
                mk.hot_act = None; // 늘리기를 마친 창: 다시 시작만
            }
            if mk.hot_act.is_some() && copy.is_none() && win.pending_copy().is_none() {
                break; // 단축키: 맡긴 복사가 끝난 뒤에 닫음
            }
            // 창을 연 직후 한 번 (폴더 읽기)
            if !started_win {
                started_win = true;
                self.tool_job(&mut l.env, l.usbio, &mut scratch[..], lens, |h| win.start(h));
                redraw = true;
            }
            redraw |= win.tick((hal::time::tsc() / (tsc_hz / 1000).max(1)) as u32);
            // 인쇄 용지 창: 새 인쇄 글과 지금 MSX 화면 (0.2 초마다)
            if hal::time::tsc().wrapping_sub(watch_at) > tsc_hz / 5 {
                watch_at = hal::time::tsc();
                redraw |= win.printer(&self.prn.buf[..self.prn.len]);
                let (vdp, lines) = (&self.m.dev.video.vdp, self.disp.scr.disp_lines);
                let got = win.screen_buf().and_then(|b| msx_core::capture::vdp_raw(vdp, lines, b));
                if let Some((w, h)) = got {
                    redraw |= win.screen_ready(w, h);
                    if !screen_told {
                        screen_told = true;
                        let r = &self.disp.scr;
                        win.screen_from(r.x0, r.y0, r.out_w, r.out_h);
                    }
                }
            }
            done = self.tool_step_vol(
                t,
                tsc_hz,
                &mut *l,
                &mut scratch[..],
                lens,
                &mut mk,
                sc,
                &mut *win,
                &mut redraw,
            );
            done |= win.wants_close();
            // USB 늘리기: 창에서 Enter 로 확인한 뒤 한 번. 끝날 때까지 이 안에서 진행 화면을 그린다
            if !done && win.wants_grow() {
                self.grow_run(t, tsc_hz, sc, &mut *win, machine);
                while mk.poll_raw(t, l.usbio.as_mut()).is_some() {} // 하는 동안 눌린 키는 버림 (끝나자마자 Enter 로 다시 시작되지 않게)
                redraw = true;
            }
            self.live_wait_mk(l, &mut mk);
            if copy.is_none() {
                copy = win.pending_copy().map(|(s, d)| copyjob::Copy::new(s, d));
            }
            if let Some(c) = copy.as_mut() {
                if let Some(st) = l.usbio.as_mut() {
                    usbmenu::pump(st, self.link.hard.as_mut(), self.link.disk_sync.as_mut());
                }
                if let Some(ok) = c.step(
                    t,
                    tsc_hz,
                    vol_of(&mut *l.usbio, &mut self.link.fwv),
                    &mut self.copy_area,
                ) {
                    copy = None;
                    // 마지막 파일 뒤에는 창이 설정 파일을 쓴다 (작은 글)
                    blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                        with_tool_host(
                            vol_of(&mut *l.usbio, &mut self.link.fwv),
                            tsc_hz,
                            &mut scratch[..],
                            media_in_use(&self.link.hard, &self.link.disk_sync, lens.0, lens.1),
                            &mut self.link.usb_ejected,
                            |h| win.copied(ok, h),
                        )
                    });
                    redraw = true;
                }
            }
        }
        self.menu.hot_from(&mut mk, Some(a), false);
        let view_bits = win.result_bits();
        if let Some((drop, more)) = win.feed_bytes() {
            // 인쇄 용지 창에서 버리기·줄 넘기기를 누른 것을 인쇄 모음에
            if drop {
                (self.prn.len, self.prn.pv_last_len) = (0, 0);
            } else if self.prn.len > 0
                && let Some(to) = self.prn.buf.get_mut(self.prn.len..self.prn.len + more.len())
            {
                to.copy_from_slice(more);
                self.prn.len += more.len();
            }
            self.prn.seen = self.prn.len;
        }
        if win.wants_grow_boot() {
            // 표시를 못 남기면 다시 시작해도 같은 화면이므로 알리고 그만둔다
            let ok = hal::uefi::nv::request_grow(t, win.grow_boot_starts());
            bootlog::rec_now(format_args!("usb grow: restart mark written {ok}"));
            if ok {
                self.grow_reboot = true;
            } else {
                self.disp.toast.s(shell::usbtools::grow_boot_failed());
            }
        }
        self.grow_reboot |= win.wants_reboot();
        let rescan = win.wants_rescan();
        if let Some(n) = win.wants_run() {
            *run = shell::toolwin::Txt::from(n);
        }
        let changed = gd.is_some_and(|w| w.changed);
        if db.is_some() {
            self.gamedb = db;
            if changed && !self.db_write(tsc_hz, l.usbio, scratch) {
                self.disp.toast.f(S::MbDbFail, format_args!(""));
            }
        }
        // 인쇄 용지 창에서 바꾼 설정과 동작음 켬·끔
        if let Some(b) = view_bits {
            let flags = b & !shell::prnwin::F_SOUND;
            if flags != self.cur.prn_view.unwrap_or(0) {
                self.cur.prn_view = Some(flags);
            }
            let want = b & shell::prnwin::F_SOUND != 0;
            if want != (self.audio.mixer.ch_vol(msx::Ch::Io) > 0) {
                self.audio.mixer.vol[msx::Ch::Io as usize] = if want { 60 } else { 0 };
                self.audio.mixer.mute[msx::Ch::Io as usize] = false;
                apply_mix(&mut self.m.dev, &self.audio.mixer);
            }
        }
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        rescan
    }

    /// 도구 창이 닫힌 뒤: 메뉴에서 연 창이면 닫으면 그 메뉴로 (9.0.23 dialog_back — 대조 점검 39번)
    fn tool_vol_closed(&mut self) {
        self.menu.back = self.menu.snap.take();
    }

    /// F5 USB 다시 찾기: 펌웨어 볼륨 목록을 다시 만든다 (넘겨받은 USB 에는 다시 찾기가 없음)
    fn usb_rescan(&mut self, t: &BspToken, ps2_present: bool) {
        self.link.usb_ejected = 0; // 뽑아도 된다는 표시를 지움
        if self.link.fwv.is_some() {
            self.link.fwv = fwvol::FwVols::scan(t, ps2_present).filter(|f| f.count() > 0);
            self.disp.toast.f(S::UeRescan, format_args!(""));
        } else {
            self.disp.toast.f(S::UeNoRescan, format_args!(""));
        }
    }

    /// "유선·무선 켜기" 줄이 지금 켜져 있다고 보이는 값 = 사용자 스위치 (설정 `NetWiredOn`·`NetWifiOn`, 처음 상태는 둘 다 꺼짐). 실제로 켜지는지는 거기에 그 드라이버가 동작하는지가 더해진다 (옛 매크로 `net_sw_state!`)
    fn net_sw_state(&self, wifi: bool) -> bool {
        (if wifi {
            self.cur.net_wifi_on
        } else {
            self.cur.net_wired_on
        }) == Some(true)
    }

    /// "유선·무선 켜기" 줄 (9.0.23 `netdlg_key` r == 0·1 + `net_cart_ensure`): 스위치를 바꾸고(유선·무선은 따로 — 둘 다 켜면 인터넷은 유선) 곧 설정 파일에 저장해 다음 시작에 그대로 복원한다.
    /// 그 드라이버가 동작 중이면 네트워크가 곧 켜지고 꺼지며(프레임마다 `net_resolve`), 켤 때 그 종류의 카트리지가 없으면 빈 슬롯에 꽂는다(다음 틀에서 `Act::SpecialKind`).
    /// 드라이버(호스트)는 IO 코어 시작 때만 서므로 이 시작에 없으면 다음 시작부터 (옛 매크로 `net_switch!`)
    fn net_switch(
        &mut self,
        net_drv: shell::cartctl::NetDrv,
        wifi: bool,
        on: bool,
        set_check_at: &mut u64,
        pending_act: &mut Option<Act>,
    ) {
        if !wifi && on && !net_drv.wired {
            return; // 유선 랜카드가 없으면 켜지 않는다 (카트리지도 꽂지 않음, 마스터님 2026-12-08)
        }
        if wifi {
            self.cur.net_wifi_on = Some(on);
        } else {
            self.cur.net_wired_on = Some(on);
        }
        if on {
            self.cur.net_wifi = Some(wifi);
        }
        io_boot::NetProxy::set_switches(self.net_sw_state(false), self.net_sw_state(true));
        *set_check_at = 0; // 바뀐 설정을 곧바로 알아보고 저장 (자동 저장이 바뀐 뒤 2 초에 씀)
        // 이쪽 드라이버가 섰거나 아무 드라이버도 없으면 카트리지를 꽂아 둔다 (이쪽만 없으면 창이 "다음 시작부터" 를 알림)
        let mine = if wifi { net_drv.wifi } else { net_drv.wired };
        if on && (mine || net_drv == shell::cartctl::NetDrv::default()) {
            // 합친 카트리지: 유선·무선을 가르지 않고 하나만 꽂는다. 새로 꽂을 때 값은 159(9.0.23 에서도 안전한 쪽, 설계 결정 3)
            let want = shell::cartctl::NET_WIRED;
            if shell::cartctl::net_cart_slot(&self.cs.specials.present_kinds(&self.m)).is_none() {
                match shell::cartctl::free_cart_slot(&self.m) {
                    Some(f) => *pending_act = Some(Act::SpecialKind(f as u8, want as u8)),
                    None => self.disp.toast.f(S::NwNeedCart, format_args!("")),
                }
            }
        }
    }

    /// F2 글자 화면 설정(롬 ↔ `shell::netsetup`) 한 프레임. 설정 파일에 저장해야 하면 `true` (부르는 쪽이 시간 설정을 넣고 저장)
    #[allow(clippy::too_many_arguments)]
    fn net_rom_setup(
        &mut self,
        setup: &mut Option<shell::netsetup::NetSetup>,
        net_side: &mut Option<io_boot::NetProxy>,
        ntp: &mut shell::netwin::NtpRun,
        net_drv: shell::cartctl::NetDrv,
        set_check_at: &mut u64,
        pending_act: &mut Option<Act>,
        now_ms: u32,
    ) -> bool {
        if self.m.dev.net_setup_term().take_fresh() {
            let on = self.net_sw_state(true);
            let mut s = if self.m.dev.net_setup_term().is_boot() {
                let mut s = shell::netsetup::NetSetup::boot_screen(on);
                s.wide = self.m.dev.net_setup_term().is_wide();
                s
            } else {
                shell::netsetup::NetSetup::new(on)
            };
            // 이름은 실제로 접속하는 곳만 (아직이면 비움)
            s.set_saved(self.wifi_auto.picked());
            s.saved = self.cur.saved_nets();
            s.cfg = Some(shell::netwin::NetCfg::wifi_from_settings(&self.cur));
            s.boot_wait = self
                .cur
                .net_boot_wait
                .unwrap_or(shell::netwin::BOOT_WAIT_DEFAULT);
            *setup = Some(s);
        }
        if !self.m.dev.net_setup_term().is_open() {
            return setup.take().is_some_and(|s| s.changed); // 도중에 MSX 를 리셋함
        }
        let Some(s) = setup.as_mut() else {
            self.m.dev.net_setup_term().close();
            return false;
        };
        // 저장한 곳이 여럿이면 자동 접속이 고른 곳을 보임
        if s.is_boot() {
            s.set_saved(self.wifi_auto.picked());
        }
        // 상태를 쓰는 중에는 IO 코어가 네트워크 부름에 답하지 못하므로 미룸 (키는 우편함에 남음)
        if !shell::doneroute::bg_busy() {
            let mut side = net_side.as_ref().and_then(|p| p.wifi_side());
            let mut ctl = side
                .as_mut()
                .map(|p| p as &mut dyn shell::wifiwin::WifiCtl);
            s.tick(ctl.as_deref_mut(), now_ms);
            while let Some(k) = self.m.dev.net_setup_term().pop_key() {
                s.key(k, ctl.as_deref_mut(), ntp);
            }
        }
        let (sw, login) = (s.sw_req.take(), s.login.take());
        let term = self.m.dev.net_setup_term();
        if term.can_send() {
            let n = s.draw(ntp, term.buf());
            term.send(n);
        }
        let done = s.done;
        let changed = s.changed;
        let wait = s.boot_wait;
        let saved = core::mem::take(&mut s.saved_changed).then_some(s.saved);
        let cfg = s.cfg.filter(|_| core::mem::take(&mut s.cfg_changed));
        if let Some(list) = saved {
            self.cur.set_saved_nets(list);
            if self.cur.net_ssid().is_none() {
                io_boot::NetProxy::set_ssid_known(false);
            }
        }
        if let Some(mut c) = cfg {
            c.boot_wait = wait;
            c.store(&mut self.cur);
            if let Some(mut p) = net_side.as_ref().and_then(|p| p.wifi_side()) {
                p.set_config(c.manual_cfg());
            }
        }
        if wait
            != self
                .cur
                .net_boot_wait
                .unwrap_or(shell::netwin::BOOT_WAIT_DEFAULT)
        {
            self.cur.net_boot_wait = Some(wait);
            // 이번 부팅에도 바로: 설정 화면을 나간 뒤의 기다리기가 새 값을 본다
            io_boot::NetProxy::set_boot_wait(u32::from(wait) * 1000);
        }
        if let Some(on) = sw {
            self.net_switch(net_drv, true, on, set_check_at, pending_act);
        }
        if login.is_some() {
            self.net_wifi_store(login);
        }
        if done {
            *setup = None;
            self.m.dev.net_setup_term().close();
        }
        done && changed
    }

    /// 무선 네트워크 창 (9.0.23 `fe_net.inc` 무선): 설정 창(켜기·공유기·암호·부팅 대기·시간·주소·다시 연결·핑)이 먼저고,
    /// 공유기·암호 줄에서 찾기·암호 창을 열었다가 돌아온다. 닫힐 때까지 한 프레임씩 돌려 (바뀜, 켜기 줄 요청) 을 돌려준다.
    /// 바뀐 값은 설정(`cur`)에 넣어 두므로 부르는 쪽은 저장만 한다
    #[allow(clippy::too_many_arguments)]
    fn net_wifi_open(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        net_side: &mut Option<io_boot::NetProxy>,
        wifi_off: shell::wifiwin::WifiOff,
        ntp: &mut shell::netwin::NtpRun,
        net_drv: shell::cartctl::NetDrv,
        cards: &mut shell::wificard::Cards,
        wifi_pc: [u8; 8],
    ) -> (bool, Option<bool>) {
        let (t, tsc_hz, t_start) = (l.env.t, l.env.tsc_hz, l.env.t_start);
        let ms = |tsc: u64| ((tsc - t_start) * 1000 / tsc_hz) as u32;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let live = net_drv.wifi;
        let wired_sw = self.net_sw_state(false);
        let mut on = self.net_sw_state(true);
        let (mut changed, mut sw_req) = (false, None);
        let mut sel = 0;
        let mut mk = MenuKeys { topic: shell::scrhelp::NET, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::MenuOnly); // 글자를 쓰는 창: F10 만 먼저
        let sc = (self.disp.mn.h / 540).max(1);
        self.win_open(t);
        self.disp.live_dirty = None;
        macro_rules! run {
            ($win:ident, $picking:expr, $on:expr, $renamed:expr) => {
                let (mut redraw, mut done) = (true, false);
                self.wifi_hold = $picking || !$on;
                while !done && mk.hot_act.is_none() {
                    done = self.tool_step_nv(
                        t,
                        &mut mk,
                        l.usbio.as_mut(),
                        &mut $win,
                        sc,
                        &mut redraw,
                        ms(hal::time::tsc()),
                    );
                    if let Some(v) = $win.sw_req {
                        io_boot::NetProxy::set_switches(wired_sw, v);
                        self.wifi_hold = $picking || !v;
                    }
                    self.live_wait_mk(l, &mut mk);
                    if $renamed {
                        redraw = true;
                    }
                }
            };
        }
        loop {
            // 창에 보이는 이름은 실제로 접속하는 곳만
            let ssid: shell::toolwin::Txt<33> =
                shell::toolwin::Txt::from(self.wifi_auto.picked().unwrap_or(""));
            let want = {
                let cfg0 = shell::netwin::NetCfg::wifi_from_settings(&self.cur);
                let saved = self.cur.saved_nets();
                let pass_len = saved.pass_of(ssid.as_str()).map_or(0, str::len);
                let mut side = net_side.as_ref().and_then(|p| p.wifi_side());
                let ctl = side.as_mut().map(|p| p as &mut dyn shell::netwin::NetCtl);
                let mut win = shell::netwin::NetWin::new(ctl, ntp, cfg0, on)
                    .wifi(Some(ssid.as_str()), pass_len)
                    .cards(*cards);
                win.live = live;
                win.no_host = Some(shell::wifiwin::off_note(wifi_off));
                win.select(sel);
                run!(
                    win,
                    false,
                    on,
                    self.wifi_auto.picked().is_some_and(|name| {
                        win.set_wifi_name(name, saved.pass_of(name).map_or(0, str::len))
                    })
                );
                sel = win.selected();
                // 다음 부팅에 쓸 무선 카드를 바꿈: 이 PC 에 기억 (설정 파일 `NetCardPc<n>`)
                if win.card_changed
                    && let Some(c) = win.cards_now()
                    && let Some(id) = c.get(c.pick).map(|x| x.id)
                {
                    *cards = c;
                    self.cur.set_wifi_card_of_pc(wifi_pc, id);
                    bootlog::diag_note(format_args!("wifi.card pick=#{} id={} for next boot (remembered for this PC, active now=#{})", c.pick, id.text().as_str(), c.boot));
                }
                if win.changed {
                    changed = true;
                    win.cfg.store(&mut self.cur);
                    // 이번에 켠 동안의 부팅(리셋)에도 바로
                    let wait = self
                        .cur
                        .net_boot_wait
                        .unwrap_or(shell::netwin::BOOT_WAIT_DEFAULT);
                    io_boot::NetProxy::set_boot_wait(u32::from(wait) * 1000);
                }
                if let Some(v) = win.sw_req {
                    (on, sw_req) = (v, Some(v));
                }
                win.want
            };
            let Some(want) = want.filter(|_| mk.hot_act.is_none()) else {
                break;
            };
            self.disp.scr.invalidate();
            self.disp.live_dirty = None;
            let (login, saved) = {
                let mut side = net_side.as_ref().and_then(|p| p.wifi_side());
                let ctl = side
                    .as_mut()
                    .map(|p| p as &mut dyn shell::wifiwin::WifiCtl);
                let mut win = shell::wifiwin::WifiWin::new(ctl, wifi_off)
                    .with_saved(self.cur.saved_nets(), Some(ssid.as_str()));
                (win.on, win.live) = (on, live);
                if want == shell::netwin::WifiSub::Pass {
                    win = win.edit_pass(ssid.as_str());
                }
                run!(win, true, on, false);
                if let Some(v) = win.sw_req {
                    (on, sw_req) = (v, Some(v));
                }
                changed |= win.changed;
                (win.login, win.saved_changed.then_some(win.saved))
            };
            if let Some(list) = saved {
                self.cur.set_saved_nets(list);
                if self.cur.net_ssid().is_none() {
                    io_boot::NetProxy::set_ssid_known(false);
                }
            }
            self.net_wifi_store(login);
            if mk.hot_act.is_some() {
                break;
            }
            self.disp.scr.invalidate();
            self.disp.live_dirty = None;
        }
        self.wifi_hold = false;
        self.menu.hot_from(&mut mk, Some(Act::NetWifi), false);
        (changed, sw_req)
    }

    /// 무선 네트워크 창이 닫힌 뒤: 켜기 줄 요청을 받고, 롬(F2)이 부탁한 창이었으면 주소 기다림을 시작하고, 화면·키를 되돌려 놓는다 (부르는 쪽이 이어서 `f0` 을 다시 잡고 `net_wifi_store`)
    fn net_wifi_closed(
        &mut self,
        sw_req: Option<bool>,
        net_drv: shell::cartctl::NetDrv,
        set_check_at: &mut u64,
        pending_act: &mut Option<Act>,
    ) {
        if let Some(on) = sw_req {
            self.net_switch(net_drv, true, on, set_check_at, pending_act);
        }
        io_boot::NetProxy::boot_setup_closed(); // 롬(F2)이 부탁한 창이었으면 이제부터 주소를 기다림
        self.m.dev.net_boot_setup_closed();
        self.menu.back = self.menu.snap.take(); // 메뉴에서 열었으면 닫을 때 그 메뉴로 (9.0.23 dialog_back)
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
    }

    /// 유선 네트워크 창 열기 (3차 C, 9.0.23 `fe_net.inc` 유선 부분: 상태·주소 설정·다시 연결·핑·인터넷 시간): 닫힐 때까지 한 프레임씩 돌려 (바뀜, 고친 주소 설정, 켜기 줄 요청) 을 돌려준다.
    /// 닫힌 뒤는 `net_wired_closed` 와 부르는 쪽의 설정 저장(`net_settings_save`)
    fn net_wired_open(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        net_side: &mut Option<io_boot::NetProxy>,
        ntp: &mut shell::netwin::NtpRun,
        net_drv: shell::cartctl::NetDrv,
    ) -> (bool, shell::netwin::NetCfg, Option<bool>) {
        let (t, tsc_hz, t_start) = (l.env.t, l.env.tsc_hz, l.env.t_start);
        let ms = |tsc: u64| ((tsc - t_start) * 1000 / tsc_hz) as u32;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        let cfg0 = shell::netwin::NetCfg::from_settings(&self.cur);
        let wired_sw0 = self.net_sw_state(false);
        let wifi_sw = self.net_sw_state(true);
        // 유선 창은 유선 랜카드의 상태·주소만 본다 (무선과 따로)
        let mut side = net_side.as_ref().and_then(|p| p.wired_side());
        let ctl = side.as_mut().map(|p| p as &mut dyn shell::netwin::NetCtl);
        let mut win = shell::netwin::NetWin::new(ctl, ntp, cfg0, wired_sw0);
        win.wired_card(net_drv.wired); // 랜카드가 없으면 꺼짐으로 보이고 켤 수 없음
        let mut mk = MenuKeys { topic: shell::scrhelp::NET, ..Default::default() };
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::MenuOnly); // 글자를 쓰는 창: F10 만 먼저
        let sc = (self.disp.mn.h / 540).max(1);
        self.win_open(t);
        self.disp.live_dirty = None;
        let (mut redraw, mut done) = (true, false);
        while !done && mk.hot_act.is_none() {
            done = self.tool_step_nv(
                t,
                &mut mk,
                l.usbio.as_mut(),
                &mut win,
                sc,
                &mut redraw,
                ms(hal::time::tsc()),
            );
            if let Some(v) = win.sw_req {
                io_boot::NetProxy::set_switches(v, wifi_sw);
            }
            self.live_wait_mk(l, &mut mk);
        }
        self.menu.hot_from(&mut mk, Some(Act::NetWired), false);
        (win.changed, win.cfg, win.sw_req)
    }

    /// 유선 네트워크 창이 닫힌 뒤: 켜기 줄 요청을 받고, 화면·키를 되돌려 놓는다 (부르는 쪽이 이어서 `f0` 을 다시 잡고 설정 저장)
    fn net_wired_closed(
        &mut self,
        sw_req: Option<bool>,
        net_drv: shell::cartctl::NetDrv,
        set_check_at: &mut u64,
        pending_act: &mut Option<Act>,
    ) {
        if let Some(on) = sw_req {
            self.net_switch(net_drv, false, on, set_check_at, pending_act);
        }
        self.menu.back = self.menu.snap.take(); // 메뉴에서 열었으면 닫을 때 그 메뉴로 (9.0.23 dialog_back)
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
    }

    /// 무선 창에서 접속했으면 공유기·암호를 설정에 넣고 다음 부팅의 자동 접속을 끈다 (부르는 쪽이 이어서 `net_settings_save`)
    fn net_wifi_store(&mut self, login: Option<WifiLogin>) {
        if let Some((s, sl, p, pl)) = login {
            let name = core::str::from_utf8(&s[..sl]).unwrap_or("");
            self.cur
                .remember_net(name, core::str::from_utf8(&p[..pl]).unwrap_or(""));
            self.cur.net_wifi = Some(true);
            io_boot::NetProxy::set_ssid_known(true);
            self.wifi_auto.done(name);
        }
    }

    /// 바뀐 네트워크 설정을 설정 파일에 쓰고 알림 (9.0.23 Esc 닫기(저장)): 넘겨받은 USB 면 **기다리지 않는다** — 바뀐 설정은 이미 `cur` 에 들어 있으므로
    /// 자동 저장이 곧(`set_check_at = 0`) IO 코어에 쓰기를 걸고(실패하면 간격을 늘려 다시), 맡길 코어가 없는 펌웨어 볼륨일 때만 그 자리에서 씀.
    /// (예전에는 여기서 밀린 하드·플로피 쓰기를 최대 5 초 기다렸다 — 메인 고리가 USB 쓰기 오류와 같이 멈춤, 2026-12-21)
    fn net_settings_save(
        &mut self,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        pers: &mut usbmenu::Persist,
        set_check_at: &mut u64,
        set_toast: &mut shell::wnote::SaveToast,
    ) {
        // 넘겨받은 USB: 쓰기는 곧 IO 코어에 걸리고, "저장했습니다" 는 실제로 써진 뒤(`set_take` 성공)에 띄운다
        if usbio.is_some() {
            *set_check_at = 0;
            set_toast.request();
            return;
        }
        let r = match self.link.fwv.as_deref_mut() {
            Some(f) => blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                pers.save_settings(f, tsc_hz, &mut [], &self.cur)
            }),
            None => tr(S::SaveFailNoUsb),
        };
        self.disp.toast.s(if r.is_empty() || r == tr(S::Saved) {
            tr(S::NwSaved) // 실패하면 알림 띠가 따로 알린다
        } else {
            r
        });
    }

    /// 9.0.23 `hd_auto_cart`·`hd_cart_chosen` 가 `special_apply(n, kind, 1)` 로 하드용 카트리지를 슬롯 `sn` 에 꽂는 일: 롬을 `Machines\` 에서 읽고(가상 하드는 드라이버 뱅크를 붙여 만들고)
    /// `extdev::insert` 로 꽂는다. 꽂았으면 `true` (같은 카트리지가 이미 있으면 `Same` 이라 `false` — 9.0.23 도 quiet 로 돌려줌) (옛 매크로 `hd_cart_put!`)
    #[allow(clippy::too_many_arguments)]
    fn hd_cart_put<'a>(
        m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
        cs: &mut Cart<'a>,
        t: &BspToken,
        tsc_hz: u64,
        rt_bufs: &mut Option<(&'static mut [u8], &'static mut [u8])>,
        ini: &Settings,
        vhd_on: &mut bool,
        sn: usize,
        sp: &msx_core::spcat::SpCart,
        vol: &mut dyn usbmenu::Vol,
    ) -> bool {
        let mut ok = false;
        if rt_bufs.is_none() {
            *rt_bufs = hal::uefi::alloc_pages(t, msx::ROM_MAX, false).zip(hal::uefi::alloc_pages(
                t,
                io_boot::CH,
                false,
            ));
        }
        if let Some((rb, sb)) = rt_bufs.as_mut() {
            let mut rom_n = 0usize;
            for cand in shell::cartctl::rom_candidates(sp) {
                let mut pb = PathBuf::new();
                pb.push("\\Machines\\").push(cand);
                if let Some(k) = usbmenu::read_path(&mut *vol, tsc_hz, sb, pb.as_str(), rb) {
                    rom_n = k;
                    break;
                }
            }
            let vhd_kind = matches!(sp.how, msx_core::spcat::SPK_VHD | msx_core::spcat::SPK_VHD3);
            if vhd_kind && rom_n > 0 {
                rom_n = vhdboot::build_in_place(
                    rb,
                    rom_n,
                    if sp.how == msx_core::spcat::SPK_VHD3 {
                        3
                    } else {
                        2
                    },
                    ini.nextor_patch.unwrap_or(0),
                )
                .unwrap_or(0);
            }
            let rom = (rom_n > 0).then(|| &rb[..rom_n]);
            if extdev::insert(t, m, &mut cs.specials, sn, sp, rom, Some(&mut *vol), tsc_hz).is_ok()
            {
                if sn < msx::CART_SLOTS {
                    cs.sram_special[sn] = true; // 특수 카트리지 (저장 이름은 롬 이름을 안 씀)
                    cs.sram_rom[sn].1 = 0;
                }
                if vhd_kind {
                    *vhd_on = true;
                    if let Some(v) = m.dev.media.vhd_vols.as_deref_mut() {
                        v.lfn = ini.vfat_lfn != Some(false);
                    }
                }
                ok = true;
            }
        }
        ok
    }

    /// 하드용 카트리지 고르기 창(15)에서 예를 한 뒤 (9.0.23 `hd_cart_chosen`): 고른 카트리지(`sel` 1 = NEXTOR3.X, 아니면 NEXTOR2.X)를 마지막 빈 슬롯에 꽂는다. 꽂았으면 true,
    /// 빈 슬롯이 없거나 꽂기 실패면 알리고 false (부르는 쪽이 이어서 하드 이미지·가상 하드를 잇거나 되돌림)
    #[allow(clippy::too_many_arguments)]
    fn hd_cart_chosen(
        &mut self,
        usbio: &mut Option<io_boot::Storage>,
        rt_bufs: &mut Option<(&'static mut [u8], &'static mut [u8])>,
        ini: &Settings,
        vhd_on: &mut bool,
        t: &BspToken,
        tsc_hz: u64,
        sel: usize,
    ) -> bool {
        // 다른 판의 가상 하드 카트리지가 꽂혀 있으면 그 자리에 바꿔 꽂는다 (폴더의 NEXTOR.SYS 판에 맞춤)
        let held = (0..msx::CART_SLOTS).find(|&k| {
            self.m.dev.slots.carts[k]
                .as_ref()
                .is_some_and(|c| c.mapper == Mapper::Vhd)
        });
        if sel == 2 {
            // IDE (Sunrise) 로 부팅 (9.0.23 `vhd_dos_mode`): Nextor 판 카트리지가 있으면 빼야 Sunrise 가 가상 하드를 IDE 디스크로 받는다
            if let Some(k) = held {
                self.cs.specials.eject(&mut self.m, k);
                self.cs.sram_special[k] = false;
                self.cs.sram_rom[k].1 = 0;
            }
            if self.m.dev.media.vhd_vols.is_none() {
                match vhdboot::make_vols(t) {
                    Some(v) => {
                        v.lfn = ini.vfat_lfn != Some(false);
                        self.m.dev.media.vhd_vols = Some(v);
                    }
                    None => {
                        self.disp.toast.f(S::MbHdFail, format_args!(""));
                        return false;
                    }
                }
            }
            *vhd_on = true;
            if vhdboot::sunrise_mode(&self.m, &self.cs.specials) {
                return true; // 이미 꽂혀 있음
            }
            let Some(sn) = held.or_else(|| shell::cartctl::free_cart_slot(&self.m)) else {
                no_slot_toast(&mut self.disp.toast);
                return false;
            };
            let vol: Option<&mut dyn usbmenu::Vol> =
                usbio.as_mut().map(|s| s as &mut dyn usbmenu::Vol);
            return if vol
                .zip(msx_core::spcat::by_kind(vhdboot::SUNRISE_KIND))
                .is_some_and(|(v, sp)| {
                    Self::hd_cart_put(
                        &mut self.m,
                        &mut self.cs,
                        t,
                        tsc_hz,
                        rt_bufs,
                        ini,
                        vhd_on,
                        sn,
                        sp,
                        v,
                    )
                }) {
                true
            } else {
                self.disp.toast.f(S::MbHdFail, format_args!(""));
                false
            };
        }
        match held.or_else(|| shell::cartctl::free_cart_slot(&self.m)) {
            None => {
                no_slot_toast(&mut self.disp.toast);
                false
            }
            Some(sn) => {
                let kind = if sel == 1 { 73 } else { 49 };
                let vol: Option<&mut dyn usbmenu::Vol> =
                    usbio.as_mut().map(|s| s as &mut dyn usbmenu::Vol);
                if vol
                    .zip(msx_core::spcat::by_kind(kind))
                    .is_some_and(|(v, sp)| {
                        Self::hd_cart_put(
                            &mut self.m,
                            &mut self.cs,
                            t,
                            tsc_hz,
                            rt_bufs,
                            ini,
                            vhd_on,
                            sn,
                            sp,
                            v,
                        )
                    })
                {
                    true
                } else {
                    self.disp.toast.f(S::MbHdFail, format_args!(""));
                    false
                }
            }
        }
    }

    /// 끝낼까요? / PC 를 다시 시작할까요? 확인 창 열기 (9.0.23 `pq_act` 확인 창 = 창 15, 예·아니오): 예면 true (닫힌 뒤는 `exit_silence` 와 부르는 쪽의 정리)
    fn exit_ask(&mut self, l: &mut LiveLoc<'_, '_>, reboot: bool) -> bool {
        let kind = if reboot {
            shell::askwin::Kind::Reboot
        } else {
            shell::askwin::Kind::Exit
        };
        self.ask_window(l, kind, 0) == shell::askwin::Answer::Yes(0)
    }

    /// 끝내기·재부팅 확인에서 예 한 뒤: USB MIDI 기계가 있으면 울리던 음이 남지 않게 16 채널 소리 끄기 (9.0.23 `A_EXIT_NOW` 의 `silence_all`)
    fn exit_silence(&mut self, usbio: &mut Option<io_boot::Storage>) {
        self.m.dev.midi_home(); // 일꾼에 맡긴 MIDI 합성이 끝나기를 기다려 거둔 뒤에야 나간다 (일꾼이 지워질 메모리를 쓰지 않게)
        if self
            .m
            .dev
            .ext
            .synth
            .midibus
            .as_deref()
            .is_some_and(|b| b.find(msx_core::mididev::MDK_USB).is_some())
            && let Some(u) = usbio.as_mut().filter(|u| u.has_midi())
        {
            u.midi_send(&shell::midicfg::silence_bytes());
        }
    }

    /// 가상 하드 용량 부족 안내 창 (9.0.23 창 22, `shell::vhdform::Notice`): `ask_window` 와 같은 길 — 화면을 올리고 키를 기다려 고른 것(`NoticeEv`)을 돌려준다 (옛 매크로 `vhd_notice_window!`)
    fn vhd_notice_window(
        &mut self,
        l: &mut LiveLoc<'_, '_>,
        notice: shell::vhdform::Notice,
    ) -> (shell::vhdform::NoticeEv, shell::vhdform::Notice) {
        let mut mk = MenuKeys::default();
        mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::InPlace);
        let sc = (self.disp.mn.h / 540).max(1);
        let mut win = notice;
        let mut redraw = true;
        let mut ev = shell::vhdform::NoticeEv::Stay;
        self.win_open(l.env.t);
        self.disp.live_dirty = None;
        while ev == shell::vhdform::NoticeEv::Stay {
            ev = self.win_step_raw(
                l.env.t,
                &mut mk,
                l.usbio.as_mut(),
                &mut win,
                sc,
                &mut redraw,
            );
            self.live_wait_mk(l, &mut mk);
        }
        self.disp.scr.invalidate();
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        (ev, win)
    }

    /// 하드 이미지를 실행 중에 이을 카트리지가 있는가 (9.0.23 `hd_cart_ok`: IDE 카트리지 또는 가상 하드 카트리지) (옛 매크로 `hd_cart_ok!` 의 몸통)
    fn hd_cart_ok(&self) -> bool {
        self.m.dev.has_ide() || self.m.dev.vhd_on()
    }

    /// 9.0.23 hd_eject_unit(1): IDE 슬레이브 하드 이미지만 뗀다 (밀린 쓰기는 부르는 쪽이 먼저 `finish_all`). 뗐으면 `true` (옛 매크로 `hd_eject1!` 의 몸통)
    fn hd_eject1(&mut self, hd2_cur: &mut shell::envrec::CStr<{ shell::envrec::HD_PATH }>) -> bool {
        let had = !hd2_cur.is_empty()
            || self
                .link
                .hard
                .as_ref()
                .is_some_and(usbmenu::HardDisk::has_slave);
        if let Some(h) = self.link.hard.as_mut() {
            h.close_slave();
        }
        self.m.dev.media.ide.dev[1].attach(0);
        hd2_cur.clear();
        had
    }

    /// 하드 이미지를 이어 줄 카트리지에 잇는다 (9.0.23 `hd_insert` 의 뒷부분): 앞서 넣은 이미지는 먼저 뗌 → 가상 하드 카트리지면 장치 2(C:)로(`vhd_img`), 아니면 IDE 마스터에 붙임
    /// → `HdResetInsert`(기본 켜짐)면 MSX 다시 시작(`power_on`). `path` = 이미지의 USB 안 경로 바이트(앞 `pl` 개) (옛 매크로 `hd_connect!`)
    fn hd_connect(&mut self, l: &mut VhdLoc<'_>, t: &BspToken, pl: usize, size: u64, path: &[u8]) {
        if !self.hd_cart_ok() || l.usbio.is_none() || self.link.bhd.is_some() || l.scsi_hd {
            self.disp.toast.f(S::MbHdNoide, format_args!(""));
        } else if let Some(buf) = hal::uefi::alloc_pages(t, 128, false) {
            let buf: &'static [u8] = {
                buf[..pl].copy_from_slice(&path[..pl]);
                buf
            };
            let p = core::str::from_utf8(&buf[..pl]).unwrap_or("");
            let secs = (size / 512).min(u64::from(u32::MAX)) as u32;
            if self.link.hard.is_some() {
                // 9.0.23 hd_insert 는 먼저 hd_eject() — 가상 하드 카트리지로 이었던 이미지면 자동으로 꽂은 그 카트리지까지 빼 새 이미지가 안 보이게 되므로, 카트리지는 그대로 두고 이미지만 뗀다
                self.link.hard = None; // 슬레이브의 캐시도 함께 사라짐 (`hd_eject_unit(0)` 은 슬레이브도 뺌)
                self.m.dev.media.ide.dev[0].attach(0);
                self.m.dev.media.ide.dev[1].attach(0);
                l.hd2_cur.clear();
                self.m.dev.media.vhd.img.detach();
            }
            if self.m.dev.vhd_on() {
                self.m.dev.media.vhd.img.attach(secs); // X86MSX VHD 카트리지: 이미지를 MBR 째 장치 2 로 (`vhd_img = 1; vhd_img_chg()`)
            } else {
                self.m.dev.vhd_ide_attach([None, None]); // IDE (Sunrise) 판으로 가상 하드가 받치던 장치는 떼고 이미지로
                self.m.dev.media.ide.dev[0].attach(secs);
                self.m.dev.media.ide.async_mode = true;
            }
            self.link.hard = Some(usbmenu::HardDisk::open(p, l.disk_write));
            l.media.set_hard(p);
            self.disp.toast.two_as(
                S::MbHdIn,
                shell::browse_ui::pick(
                    "하드 디스크를 마운트했습니다:",
                    "Hard disk mounted:",
                    "ハードディスクをマウントしました:",
                ),
                format_args!("{}", shell::mediactl::split_path(p).1),
            );
            if self.reset.hd_ins && self.menu.hard_back.is_none() {
                // 하드 디스크 창에서 넣은 일(`hard_back` 가 남아 있음)은 다시 시작하지 않음 — 창에서 F5 로 직접
                msx::reset(&mut self.m); // 9.0.23 `hd_reset_insert`(기본 켜짐): 삽입 뒤 다시 시작(power_on) — 새 카트리지·디스크를 BIOS 가 찾도록
            }
        }
    }

    /// IDE 슬레이브 하드 이미지 넣기 (9.0.23 `hd2_insert` 의 뒷부분): 마스터(`hard`, 옛 캐시 길)가 있어야 함 — 없으면 `S_HD_FAIL`. 앞서 넣은 슬레이브는 먼저 뗌 (`hd_eject_unit(1)`)
    /// → 이미지를 슬레이브에 붙이고 `HdResetInsert`(기본 켜짐)이고 IDE 카트리지가 있으면 MSX 다시 시작(`power_on`). 마스터와 달리 가상 하드 카트리지로 잇는 길은 없다(장치 2 는 하나뿐) (옛 매크로 `hd2_connect!`)
    fn hd2_connect(&mut self, l: &mut VhdLoc<'_>, t: &BspToken, pl: usize, size: u64, path: &[u8]) {
        let name = shell::mediactl::split_path(core::str::from_utf8(&path[..pl]).unwrap_or("")).1;
        if l.usbio.is_none() {
            self.disp.toast.f(S::MbHdNoide, format_args!("")); // 마스터 `hd_connect` 와 같음 (USB 를 넘겨받지 못한 판)
        } else if self.link.bhd.is_some() || l.scsi_hd {
            self.disp.toast.f(S::MbHdFail, format_args!("{name}")); // 새 저장장치 구조(`HdBlock`)·SCSI 메모리 이미지의 마스터에는 슬레이브를 못 잇는다 (옛 캐시 길만 — 9.0.23 과 다른 점)
        } else if let Some(buf) = hal::uefi::alloc_pages(t, 128, false) {
            let _ = self.hd_eject1(l.hd2_cur);
            match self.link.hard.as_mut() {
                Some(h) => {
                    let buf: &'static [u8] = {
                        buf[..pl].copy_from_slice(&path[..pl]);
                        buf
                    };
                    let p = core::str::from_utf8(&buf[..pl]).unwrap_or("");
                    let secs = (size / 512).min(u64::from(u32::MAX)) as u32;
                    h.open_slave(p);
                    self.m.dev.media.ide.dev[1].attach(secs);
                    self.m.dev.media.ide.async_mode = true;
                    l.hd2_cur.set(p.as_bytes());
                    self.disp.toast.two_as(
                        S::MbHdIn,
                        shell::browse_ui::pick(
                            "하드 디스크를 마운트했습니다:",
                            "Hard disk mounted:",
                            "ハードディスクをマウントしました:",
                        ),
                        format_args!("{name}"),
                    );
                    if self.reset.hd_ins && self.m.dev.has_ide() && self.menu.hard_back.is_none() {
                        msx::reset(&mut self.m); // 9.0.23 `hd_reset_insert && ide_cart_slot() >= 0`: 삽입 뒤 다시 시작(power_on)
                    }
                }
                _ => self.disp.toast.f(S::MbHdFail, format_args!("{name}")), // 9.0.23 `!hd_secs` → S_HD_FAIL (마스터가 있어야 함)
            }
        }
    }

    /// 가상 하드 폴더(`VhdDir1~6`)를 (다시) 마운트하고 못 올린 칸은 알린다 (9.0.23 `vhd_mount_all` + `vhd_toast_full`: 용량이 모자란 칸은 처음엔 안내 창(22, `vn_mask` — 프레임 루프가 엶),
    /// 같은 드라이브가 또 모자라면 한 줄 알림 "폴더 : 필요 N MB / 설정 M MB → S MB 이상") (옛 매크로 `vhd_remount_now!`)
    /// 돌려줌 = 칸마다 마운트하지 못한 이유 (`None` = 됐거나 비어 있음)
    fn vhd_remount_now(
        &mut self,
        l: &mut VhdLoc<'_>,
        t: &BspToken,
        tsc_hz: u64,
    ) -> [Option<&'static str>; msx_core::vhd::VHD_N] {
        let mut bad: [Option<&'static str>; msx_core::vhd::VHD_N] = [None; msx_core::vhd::VHD_N];
        if vhd_any(l.ini)
            && usb_host_attach(
                t,
                &mut self.m,
                l.usbio,
                &mut self.link.fwv,
                tsc_hz,
                l.fw_host_p,
                false,
            )
        {
            if self.m.dev.vhd_dirty() {
                let _ = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                    self.m.dev.vhd_sync(0)
                });
            }
            self.m.dev.vhd_unmount_all();
            let ide = vhdboot::sunrise_mode(&self.m, &self.cs.specials);
            let _ = vhdboot::mount_all_with(
                &mut self.m,
                l.ini,
                ide,
                &mut |a| note(t, a),
                &mut |i, e| bad[i] = Some(e),
            );
            for (i, e) in bad.iter().enumerate() {
                let Some(e) = *e else { continue };
                let dir = l.ini.vhd_dir(i).unwrap_or("");
                match e {
                    "full" => {
                        if l.vn_shown & (1 << i) == 0 {
                            *l.vn_mask |= 1 << i;
                        } else {
                            let need = self.m.dev.vhd_need_mb(i);
                            let sug = msx_core::vhd::suggest_mb(need);
                            let mut tx = shell::toolwin::Txt::<160>::new();
                            tx.push(dir)
                                .push(tr(S::VnToastNeeds))
                                .num(u64::from(need))
                                .push(tr(S::VnToastSet))
                                .num(u64::from(l.ini.vhd_size[i].0))
                                .push(" MB");
                            if sug > 0 {
                                tx.push(" -> ").num(u64::from(sug)).push(tr(S::VnMbMore));
                            }
                            self.disp
                                .toast
                                .two(S::MbVhdFull, format_args!("{}", tx.as_str()));
                        }
                    }
                    "root" => self.disp.toast.two(S::MbVhdRootfull, format_args!("{dir}")),
                    // 하드 쪽은 "연결" 대신 "마운트" (마스터님과 정함). 이유도 붙인다
                    _ => self.disp.toast.two_as(
                        S::MbVhdMountFail,
                        shell::browse_ui::pick(
                            "가상 하드를 마운트하지 못했습니다:",
                            "Could not mount the virtual disk:",
                            "仮想ディスクをマウントできません:",
                        ),
                        format_args!("{dir} ({e})"),
                    ),
                }
            }
        }
        bad
    }

    /// 가상 하드 폴더 연결의 뒷부분 (9.0.23 `vhd_connect` 의 카트리지가 있을 때): 설정(`ini`·`cur`)에는 이미 넣어 둠 → 마운트하고 `VhdResetInsert`(기본 켜짐)면 다시 시작(`power_on`),
    /// 아니면 마운트만 → 알림. DOS2 방식 볼륨인데 매퍼 RAM 이 96 KB 미만이면 그 안내(`dos2_mapper_hint`) (옛 매크로 `vhd_connect_apply!`)
    fn vhd_connect_apply(&mut self, l: &mut VhdLoc<'_>, t: &BspToken, tsc_hz: u64, i: usize) {
        let bad = self.vhd_remount_now(l, t, tsc_hz);
        if self.reset.vhd_ins && self.menu.hard_back.is_none() {
            msx::reset(&mut self.m); // 하드 디스크 창에서 연결한 일은 다시 시작하지 않음 (창에서 F5)
        }
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        if bad.get(i).copied().flatten().is_none() {
            self.disp.toast.two_as(
                S::MbVhdConn,
                shell::browse_ui::pick(
                    "가상 하드를 마운트했습니다:",
                    "Virtual disk mounted:",
                    "仮想ディスクをマウントしました:",
                ),
                format_args!("{}", l.ini.vhd_dir(i).unwrap_or("")),
            ); // 못 했으면 그 알림만 (위에서 띄움)
        }
        if self.m.dev.vhd_dos2_mapper_short() {
            self.disp
                .toast
                .two(S::MbDos2MapperT, format_args!("{}", tr(S::MbDos2MapperD)));
        }
    }

    /// 하드용 카트리지가 빠졌을 때: 밀린 쓰기를 내보내고 가상 하드 폴더를 모두 푼다 (폴더 안 파일은 그대로)
    fn vhd_drop_all(&mut self, ini: &mut Settings) {
        if self.m.dev.vhd_dirty() {
            let _ = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                self.m.dev.vhd_sync(0)
            });
        }
        self.m.dev.vhd_unmount_all();
        for i in 0..msx_core::vhd::VHD_N {
            ini.set_vhd_dir(i, "");
            self.cur.set_vhd_dir(i, "");
        }
        self.disp.toast.two_as(
            S::MbVhdDisc,
            shell::browse_ui::pick(
                "카트리지를 빼서 가상 하드 마운트를 풀었습니다",
                "Cartridge removed - virtual disk unmounted",
                "カートリッジを抜いたため仮想ディスクのマウントを解除しました",
            ),
            format_args!(""),
        );
    }

    /// 가상 하드 연결 끊기 (9.0.23 `vb_key_i` 의 Del): 설정에서 폴더를 비우고, 마지막 가상 하드면 가상 하드 카트리지도 빼고(아니면 남은 폴더를 다시 마운트),
    /// `VhdResetInsert` 면 다시 시작 → 알림 (옛 매크로 `vhd_disconnect!`)
    /// `quiet` = 하드 디스크 창에서 끊음 — 설정이 켜져 있어도 다시 시작하지 않음
    fn vhd_disconnect(
        &mut self,
        l: &mut VhdLoc<'_>,
        t: &BspToken,
        tsc_hz: u64,
        i: usize,
        quiet: bool,
    ) {
        if let Some(d) = l.ini.vhd_dir(i) {
            let mut nm = [0u8; settings::VHD_DIR_MAX];
            nm[..d.len()].copy_from_slice(d.as_bytes());
            let nl = d.len();
            if self.m.dev.vhd_dirty() {
                let _ = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                    self.m.dev.vhd_sync(0)
                }); // 밀린 쓰기를 먼저
            }
            l.ini.set_vhd_dir(i, "");
            self.cur.set_vhd_dir(i, "");
            if self.m.dev.vhd_ide_on() {
                // IDE (Sunrise) 판: 남은 폴더를 다시 올리거나, 없으면 내리고 IDE 장치를 떼고 Sunrise 카트리지도 뺌 (X86MSX VHD 판과 같이)
                if vhd_any(l.ini) {
                    let _ = self.vhd_remount_now(l, t, tsc_hz);
                } else {
                    self.m.dev.vhd_unmount_all();
                    for k in 0..msx::CART_SLOTS {
                        if self.cs.specials.kind(k) == Some(vhdboot::SUNRISE_KIND)
                            && self.m.dev.slots.carts[k].is_some()
                        {
                            self.sram_save_slot(tsc_hz, l.name, l.usbio, k);
                            self.cs.specials.eject(&mut self.m, k);
                            self.cs.sram_special[k] = false;
                            self.cs.sram_rom[k].1 = 0;
                        }
                    }
                }
            } else if self.m.dev.vhd_on() {
                if vhd_any(l.ini) {
                    let _ = self.vhd_remount_now(l, t, tsc_hz);
                } else {
                    self.m.dev.vhd_unmount_all();
                    for k in 0..msx::CART_SLOTS {
                        if self.m.dev.slots.carts[k]
                            .as_ref()
                            .is_some_and(|c| c.mapper == Mapper::Vhd)
                        {
                            self.sram_save_slot(tsc_hz, l.name, l.usbio, k);
                            self.cs.specials.eject(&mut self.m, k);
                            self.cs.sram_special[k] = false;
                            self.cs.sram_rom[k].1 = 0;
                        }
                    }
                }
            }
            if self.reset.vhd_ins && !quiet {
                msx::reset(&mut self.m);
            }
            self.hid
                .kb
                .release_all(&self.hid.remap, &mut self.hid.kbd16);
            self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
            self.disp.toast.two_as(
                S::MbVhdDisc,
                shell::browse_ui::pick(
                    "가상 하드 마운트를 풀었습니다:",
                    "Virtual disk unmounted:",
                    "仮想ディスクのマウントを解除しました:",
                ),
                format_args!("{}", core::str::from_utf8(&nm[..nl]).unwrap_or("")),
            );
        }
    }

    /// 용량 부족 안내 창(`vhd_notice_window`)이 닫힌 뒤 (9.0.23 창 22 의 [적용]·[설정 열기]): 적용이면 권장 용량으로 올려 설정 파일에 쓰고 연결(삽입 후 리셋 설정대로),
    /// 설정 열기면 USB 메뉴를 다시 띄울 요청을 세우고 그 폴더의 설정 창에 미리 채울 (드라이브, 용량)을 돌려줌 (옛 `main_loop` 안 `match ev`)
    fn vhd_notice_finish(
        &mut self,
        l: &mut VhdLoc<'_>,
        t: &BspToken,
        tsc_hz: u64,
        i: usize,
        ev: shell::vhdform::NoticeEv,
        notice: &shell::vhdform::Notice,
    ) -> Option<(u8, u32)> {
        let mut form_req = None;
        let ck = l.ini.vhd_size[i].1;
        match ev {
            shell::vhdform::NoticeEv::Apply => {
                // 권장 용량으로 올려 설정 파일에 쓰고 연결 (삽입 후 리셋 설정대로)
                let dir = l.ini.vhd_dir(i).unwrap_or("");
                let mut wrote = false;
                let mut pb = [0u8; io_svc::PATH_MAX];
                let mut cb = [0u8; io_svc::PATH_MAX];
                if let Some(st) = l.usbio.as_mut()
                    && let Some((vol, n)) = shell::menu::vol_path_of_dir(dir, &mut pb)
                    && let Some(cn) = shell::menu::join(
                        core::str::from_utf8(&pb[..n]).unwrap_or(""),
                        msx_core::vhd::VHD_CFG,
                        &mut cb,
                    )
                {
                    let keep = usbmenu::Vol::vol_cur(st);
                    usbmenu::Vol::vol_select(st, vol);
                    let mut body = [0u8; 64];
                    let bn = msx_core::vhd::cfg_render(notice.sug, i32::from(ck), &mut body);
                    wrote = usbmenu::Vol::save_cur(
                        st,
                        tsc_hz,
                        core::str::from_utf8(&cb[..cn]).unwrap_or(""),
                        &body[..bn],
                        &mut [],
                    ) == usbmenu::SaveRes::Saved;
                    usbmenu::Vol::vol_select(st, keep);
                }
                if wrote {
                    l.ini.vhd_size[i] = (notice.sug as u16, ck);
                    self.cur.vhd_size[i] = l.ini.vhd_size[i];
                    self.vhd_connect_apply(l, t, tsc_hz, i);
                    self.disp.toast.two(
                        S::VnRaised,
                        format_args!("{} MB -> {} MB", notice.have, notice.sug),
                    );
                } else {
                    self.disp.toast.f(
                        S::DirMkfail,
                        format_args!("{}", l.ini.vhd_dir(i).unwrap_or("")),
                    );
                }
            }
            shell::vhdform::NoticeEv::Settings => {
                form_req = Some((
                    i as u8,
                    if notice.sug > 0 {
                        notice.sug
                    } else {
                        notice.have
                    },
                ));
                self.want.media = true;
                self.want.vhd = Some(i as u8);
            }
            _ => {}
        }
        form_req
    }

    /// `vhd_pick_open` 가 돌려준 일을 USB 를 놓은 뒤 마무리한다: 끊기면 `vhd_disconnect`, 연결인데 하드용 카트리지가 없었으면 부르는 쪽이 띄운 고르기 창(15)의 답 `ans` 로 카트리지를 꽂고
    /// (9.0.23 `hd_cart_chosen`) 이어서 연결 — 빈 슬롯이 없거나 꽂기 실패·Esc·N 은 연결 안 함으로 되돌림(`vhd_ask_undo`), 카트리지가 있었으면 바로 연결
    fn vhd_job_finish(
        &mut self,
        l: &mut VhdLoc<'_>,
        t: &BspToken,
        tsc_hz: u64,
        job: VhdJob,
        ans: Option<shell::askwin::Answer>,
    ) {
        let (di, del, ask) = job;
        if del {
            self.vhd_disconnect(l, t, tsc_hz, di, false);
        } else if ask.is_some() {
            let mut ok = false;
            if let Some(shell::askwin::Answer::Yes(sel)) = ans {
                ok = self.hd_cart_chosen(l.usbio, l.rt_bufs, l.ini, l.vhd_on, t, tsc_hz, sel);
            }
            if ok {
                self.vhd_connect_apply(l, t, tsc_hz, di);
            } else {
                l.ini.set_vhd_dir(di, "");
                self.cur.set_vhd_dir(di, "");
            }
        } else {
            self.vhd_connect_apply(l, t, tsc_hz, di);
        }
    }

    /// 카트리지를 빼거나 바꾸기 전에 그 슬롯의 바뀐 SRAM·플래시를 USB 에 (9.0.23 `cart_remove` 의 `sram_save(n)` — 2 초 기다림 없이) (옛 매크로 `sram_save_slot!`)
    fn sram_save_slot(
        &mut self,
        tsc_hz: u64,
        name: &str,
        usbio: &mut Option<io_boot::Storage>,
        sn: usize,
    ) {
        if let Some(sc) = self.misc.sram_ctl.as_mut()
            && (msx_core::persist::cart_dirty(&self.m, sn) || sc.busy())
        // 걸어 둔 저장이 실패하면 다시 써야 하므로 그것도 기다림
        {
            let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                None => self
                    .link
                    .fwv
                    .as_deref_mut()
                    .map(|f| f as &mut dyn usbmenu::Vol),
            };
            if let Some(v) = vol {
                let _ = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                    sc.save_cart(
                        &mut self.m,
                        sn,
                        tsc_hz,
                        &sram_src(&self.cs.sram_rom, &self.cs.sram_special, name),
                        v,
                    )
                });
            }
        }
    }

    /// 슬롯 확장을 실제로 바꿈 (9.0.23 `expand_apply`): 꽂힌 카트리지를 모두 빼고(SRAM 먼저) 슬롯을 다시 나눈 뒤 다시 시작. 못 받는 값이면 알리고 0(기종 기본)으로
    #[allow(clippy::too_many_arguments)]
    fn expand_apply(
        &mut self,
        ui: &mut UiLoc<'_, '_, '_>,
        t: &BspToken,
        tsc_hz: u64,
        name: &str,
        want: u8,
    ) {
        let prof = &mut ui.spec.prof;
        let units = expand_units(prof);
        let before = msx::expand_state(prof);
        // 꽂혀 있는 것을 적어 둠 (슬롯, 서브슬롯, 내용)
        let kinds = self.cs.specials.present_kinds(&self.m);
        let mut live = [None; msx::CART_SLOTS];
        let mut lost = 0u32;
        for n in 0..msx::CART_SLOTS {
            let Some(c) = self.m.dev.slots.carts[n].as_ref() else {
                continue;
            };
            let kind = if kinds[n] >= 0 {
                kinds[n]
            } else if self.cs.sram_special[n] {
                self.cs.boot_sp[n]
            } else {
                -1
            };
            let code = if kind >= 0 {
                msx_core::spcat::setting_of_kind(i32::from(kind)).clamp(0, 255) as u8
            } else {
                0
            };
            let cell = if code != 0 {
                Some(Cell::special(code))
            } else {
                let path = &self.cs.sram_rom[n].0[..self.cs.sram_rom[n].1];
                Cell::rom(core::str::from_utf8(path).unwrap_or(""), c.mapper as u8)
            };
            live[n] = Some((c.slot, c.sub, cell));
        }
        for n in 0..msx::CART_SLOTS {
            if self.m.dev.slots.carts[n].is_some() {
                self.sram_save_slot(tsc_hz, name, ui.live.usbio, n);
                self.cs.specials.eject(&mut self.m, n);
            }
            self.cs.sram_rom[n] = ([0u8; io_svc::PATH_MAX], 0);
            self.cs.sram_special[n] = false;
        }
        let (applied, failed) = apply_expand(&mut self.m, prof, ui.native_sub, want);
        if failed {
            self.disp.toast.f(S::ExpandFail, format_args!(""));
        }
        let after = msx::expand_state(prof);
        // 다시 꽂을 것 (슬롯, 서브슬롯, 내용): 안 바뀐 슬롯은 그대로, 끈 슬롯은 Keep 이면 기억, 켠 슬롯은 기억한 것
        let mut put = [None; msx::CART_SLOTS];
        lost += self
            .cur
            .exp
            .replan(units, before, after, &live, &mut put);
        if ui.live.set_scratch.is_none() {
            *ui.live.set_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
        }
        let mut vhd_back = false;
        for &(ps, ss, cell) in put.iter().flatten() {
            let n = self.m.dev.slots.cart_at.iter().position(|&a| a == Some((ps, ss)));
            let vol: Option<&mut dyn usbmenu::Vol> = match ui.live.usbio.as_mut() {
                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                None => self
                    .link
                    .fwv
                    .as_deref_mut()
                    .map(|f| f as &mut dyn usbmenu::Vol),
            };
            let (Some(n), Some(st), Some(scratch)) = (n, vol, ui.live.set_scratch.as_deref_mut())
            else {
                lost += 1;
                continue;
            };
            let mut pc = PutCart {
                cart_buf: &mut *ui.cart_buf,
                arc: &mut ui.pers.arc,
                rt_bufs: &mut *ui.rt_bufs,
                rt_dbs: &mut *ui.rt_dbs,
                ini: ui.ini,
                vhd_on: &mut *ui.vhd_on,
                name,
            };
            let ok = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                put_cart(
                    &mut self.m,
                    &mut self.cs,
                    self.misc.sram_ctl.as_mut(),
                    t,
                    tsc_hz,
                    st,
                    scratch,
                    &mut pc,
                    n,
                    cell.special,
                    cell.path(),
                    Mapper::from_number(u32::from(cell.mapper)),
                )
            });
            if !ok {
                lost += 1;
            } else if special_by_code(cell.special).is_some_and(|sp| {
                matches!(sp.how, msx_core::spcat::SPK_VHD | msx_core::spcat::SPK_VHD3)
            }) {
                vhd_back = true;
            }
        }
        // 가상 하드 카트리지를 다시 꽂았는데 폴더가 하나도 안 올라와 있으면 올림 (켠 뒤 처음 꽂는 때)
        if vhd_back
            && vhd_any(ui.ini)
            && self
                .m
                .dev
                .media
                .vhd_vols
                .as_deref()
                .is_some_and(|v| !(0..msx_core::vhd::VHD_N).any(|i| v.is_up(i)))
            && usb_host_attach(
                t,
                &mut self.m,
                ui.live.usbio,
                &mut self.link.fwv,
                tsc_hz,
                ui.fw_host_p,
                false,
            )
        {
            let ide = vhdboot::sunrise_mode(&self.m, &self.cs.specials);
            let _ = vhdboot::mount_all_with(&mut self.m, ui.ini, ide, &mut |_| {}, &mut |_, _| {});
        }
        if lost != 0 {
            self.disp.toast.f(S::ExpandLost, format_args!("{lost}"));
        }
        self.cur.slot_expand = Some(applied);
        *ui.slot_exp = applied;
        *ui.slot_expanded = msx::expand_state(&ui.spec.prof) != 0;
        msx::reset(&mut self.m);
        self.hid
            .kb
            .release_all(&self.hid.remap, &mut self.hid.kbd16);
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
    }

    /// 창이 떠 있는 동안의 한 프레임: 입출력 → 기계 → 소리 → 화면(올리기는 미룸) → 시간 맞춤 (옛 매크로 `live_frame!`)
    fn live_tick(
        &mut self,
        env: &mut FrameEnv<'_>,
        mut usb: Option<&mut io_boot::Storage>,
        back: Option<&mut [u32]>,
    ) {
        self.live_io(env, usb.as_deref_mut());
        if let Some(st) = usb.as_deref_mut() {
            drvboot::tick(st); // 무선랜 블록 결과를 PCMEM.INI 에 (기다리지 않음, 결과가 새로 났을 때만)
        }
        self.wifi_auto_tick(((hal::time::tsc() - env.t_start) * 1000 / env.tsc_hz) as u32);
        let lf0 = hal::time::tsc();
        self.emu_frame(env, true, lf0, usb, back);
        let now = hal::time::tsc();
        if now > self.pace.target + self.pace.frame_tsc * 4 {
            self.pace.target = now;
            self.pace.resync += 1;
        }
    }
}

/// 프린터(포트 90h/91h) 모음 — 구조조정 P4 5-A: 지역 변수 `prn_buf`·`prn_len`·`prn_lost`·`prn_last_ms`·`prn_try_ms`·`pv_last_len`·`prn_mode`·`prn_preview` 를 묶음.
/// 보낸 글자는 `collect` 가 프레임마다 모으고, 저장은 메인 고리가 한다(5 초 쉬거나 버퍼가 차면 자동).
struct Prn {
    /// 못 잡으면 빈 조각 (인쇄 글을 못 모음)
    buf: &'static mut [u8],
    len: usize,
    lost: u32,
    /// 마지막으로 인쇄 바이트가 들어온 때 (ms, 9.0.23 `prn_last`)
    last_ms: u32,
    /// 마지막 자동 저장 시도 (저장이 실패해도 5 초에 한 번만 다시 시도)
    try_ms: u32,
    /// 마지막으로 저장한 인쇄 길이 (9.0.23 `pv_last_len` — 저장 뒤에도 `buf` 에 남아 '인쇄한 용지 보기'로 다시 볼 수 있음)
    pv_last_len: usize,
    /// 용지 창에서 이미 본 길이 (그만큼만 저장되면 팝업을 다시 띄우지 않음)
    seen: usize,
    /// 프린터 출력 (`PrnMode`)
    mode: u8,
    /// 인쇄 뒤 미리보기 팝업 (`PrnPreview`)
    preview: u8,
}

impl Prn {
    fn new(t: &BspToken, mode: u8, preview: u8) -> Self {
        Prn {
            buf: hal::uefi::alloc_pages(t, PRN_MAX, false).unwrap_or(&mut []),
            len: 0,
            lost: 0,
            last_ms: 0,
            try_ms: 0u32.wrapping_sub(5000),
            pv_last_len: 0,
            seen: 0,
            mode,
            preview,
        }
    }

    /// 인쇄 내용이 있으면 `save(내용, 글자 방식인가, 작업 칸, 쓰기 칸)` 으로 저장하고 알림 글을 돌려준다 (없으면 `None`). 저장에 실패해도 버린다 (9.0.23 `prn_flush`)
    fn flush(
        &mut self,
        t: &BspToken,
        st_buf: &mut Option<(&'static mut [u8], &'static mut [u8])>,
        save: impl FnOnce(
            &[u8],
            bool,
            &mut [u8],
            &mut [u8],
        ) -> Result<shell::toolwin::Txt<64>, shell::toolwin::HostRes>,
    ) -> Option<shell::toolwin::Txt<400>> {
        if self.len == 0 {
            return None;
        }
        if st_buf.is_none() {
            *st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false).zip(hal::uefi::alloc_pages(
                t,
                io_boot::CH,
                false,
            ));
        }
        match st_buf.as_mut() {
            Some((stage, scratch)) => {
                let res = save(
                    &self.buf[..self.len],
                    self.mode != 2,
                    &mut stage[..],
                    &mut scratch[..],
                );
                if res.is_ok() {
                    self.pv_last_len = self.len;
                }
                self.len = 0;
                Some(shell::prnwin::result_text(S::PrnSaved, S::PrnFail, &res))
            }
            None => Some(shell::toolwin::Txt::<400>::from(tr(S::PrnFail))),
        }
    }

    /// 이번 프레임에 프린터가 보낸 글자를 모은다(가득이면 버리고 센다)
    fn collect(&mut self, printer: &mut msx_core::printer::Printer, tsc_hz: u64) {
        let mut pb = [0u8; 256];
        loop {
            let n = printer.take(&mut pb);
            if n > 0 {
                if self.len == 0 {
                    self.pv_last_len = 0; // 9.0.23 `prn_frame`: 새 인쇄가 시작되면 지난 미리보기 자료는 덮임
                }
                self.last_ms = (hal::time::tsc() / (tsc_hz / 1000).max(1)) as u32;
            }
            let k = n.min(self.buf.len() - self.len);
            self.buf[self.len..self.len + k].copy_from_slice(&pb[..k]);
            self.len += k;
            self.lost += (n - k) as u32;
            if n < pb.len() {
                break;
            }
        }
    }
}

/// 게임 DB 에 새로 적을 때의 이름: 롬 파일 이름에서 확장자를 뺀 것
fn rom_title(rom: &([u8; io_svc::PATH_MAX], usize)) -> &str {
    let name = shell::mediactl::split_path(core::str::from_utf8(&rom.0[..rom.1]).unwrap_or("")).1;
    name.rsplit_once('.').map_or(name, |x| x.0)
}

/// 게임 DB 에 새 항목을 만들기 전에 PC 시계를 알려 둔다 (날짜·시각 칸)
fn db_clock(t: &BspToken) {
    if let Some(tm) = hal::uefi::get_time(t) {
        shell::gamedb::set_now(tm);
    }
}

/// 지금 켜져 있는 음원 (`shell::gamedb::SOUNDS` 의 비트)
fn db_sounds(m: &msx_core::machine::Machine<'_, msx::Msx<'_, ()>>) -> u8 {
    use msx::Ch;
    let d = &m.dev;
    u8::from(d.ch_present(Ch::Mm))
        | u8::from(d.ch_present(Ch::Ma) || d.ch_present(Ch::Ma2)) << 1
        | u8::from(d.ch_present(Ch::Ms)) << 2
        | u8::from(d.ch_present(Ch::Scc)) << 3
}

/// 카트리지를 꽂은 뒤: 게임 DB 에 지금 기종에서 안 된다고 되어 있거나, 없는 음원을 쓰는 게임이면 알린다 (실행은 막지 않음)
fn db_notice(
    toast: &mut Toast,
    m: &msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    game: Option<msx_core::romdb::Hex>,
    xml: &[u8],
    tier: usize,
) {
    let Some(e) = game.and_then(|h| shell::gamedb::find(xml, &h)) else {
        return;
    };
    let mut b = [0u8; 48];
    let (s, n) = if let Some(ok) = shell::gamedb::only_on(e, tier) {
        (S::MbDbOnly, shell::gamedb::tier_names(ok, &mut b))
    } else {
        let lack = e.sound & !db_sounds(m);
        if lack == 0 {
            return;
        }
        (S::MbDbSound, shell::gamedb::sound_names(lack, &mut b))
    };
    toast.f(
        s,
        format_args!("{}", core::str::from_utf8(&b[..n]).unwrap_or("")),
    );
    toast.until += toast.tsc_hz * 5 / 2; // 읽을 글이라 두 배 길게
}

/// 화면 아래 알림 띠 (메뉴 동작 결과: 속도·음량·저장됨·리셋 … 몇 초) — 구조조정 P4 단계 2: 옛 `toast_f!`·`toast_s!`·`toast_now!`·`cap_done!` 매크로와
/// 지역 변수 `toast_buf`·`toast_n`·`toast_until`·`toast_shown` 을 묶음. 그리기는 `App::emu_frame` 이 프레임마다 (`until` 까지).
struct Toast {
    buf: [u8; 160],
    n: usize,
    /// 이 TSC 까지 보임 (0 = 없음)
    until: u64,
    /// 지난 프레임에 그렸음 (사라지면 화면을 통째로 다시 그림)
    shown: bool,
    tsc_hz: u64,
    /// 말풍선의 종류와 제목 길이(0 = 글 전체가 제목, 아니면 그 뒤 한 칸 다음이 덧말)
    kind: shell::browse_ui::ToastKind,
    split: usize,
    /// 화면 아래에서 비워 둘 높이(영상 표시줄 위로), 영상 보기 안내인가, 지난번에 그린 자리
    up: u32,
    video: bool,
    last: Option<(u32, u32, u32, u32)>,
}

impl Toast {
    fn new(tsc_hz: u64) -> Self {
        Self {
            buf: [0; 160],
            n: 0,
            until: 0,
            shown: false,
            tsc_hz,
            kind: shell::browse_ui::ToastKind::Info,
            split: 0,
            up: 0,
            video: false,
            last: None,
        }
    }
    /// 영상 보기 안내 (Q): 지금 보기와 다음 Q 가 할 일
    fn video_view(&mut self, view: u8, cart: bool, up: u32) {
        let (title, sub) = shell::vidover::view_note(lang::get(), view, cart);
        self.two_as(S::StLoaded, title, format_args!("{sub}"));
        self.kind = shell::browse_ui::ToastKind::Info;
        (self.up, self.video) = (up, true);
    }
    /// 버퍼 앞 `n` 바이트를 지금부터 2.5 초 보인다
    fn post(&mut self, n: usize) {
        self.n = n;
        bootlog::diag_note(format_args!("toast: {}", self.text()));
        (self.kind, self.split) = (shell::browse_ui::ToastKind::Info, 0);
        (self.up, self.video) = (0, false);
        self.until = hal::time::tsc() + self.tsc_hz * 5 / 2;
    }
    /// 말풍선을 그린다. `left` = 남은 시간 비율 0~1000(옛 모양의 막대). 돌려줌 = 그린 곳 (x0, y0, x1, y1)
    fn draw(&self, cv: &mut overlay::Canvas<'_>, left: u32) -> (u32, u32, u32, u32) {
        let text = self.text();
        if shell::uifont::ready() {
            let (title, sub) = match (text.get(..self.split), text.get(self.split + 1..)) {
                (Some(a), Some(b)) if self.split > 0 => (a, b),
                _ => (text, ""),
            };
            let (x, y, w, h) = shell::browse_ui::draw_toast(cv, self.kind, title, sub, left, self.up);
            return (x, y, (x + w).min(cv.w), (y + h).min(cv.h));
        }
        let r = shell::ui::Ui::new(&font::SMALL, (cv.h / 540).max(1)).toast(cv, text, left);
        (r.x, r.y, (r.x + r.w).min(cv.w), (r.y + r.h).min(cv.h))
    }
    /// 문구 표의 글(`{}` 자리에 `args`)을 올린다 (옛 `toast_f!`)
    fn f(&mut self, s: S, args: core::fmt::Arguments<'_>) {
        let mut w = Cursor {
            b: &mut self.buf,
            n: 0,
        };
        let _ = lang::fill(&mut w, tr(s), args);
        let n = w.n;
        self.post(n);
        self.kind = shell::browse_ui::toast_kind(s);
    }
    /// 제목(문구 표)과 뒤에 붙일 글을 한 줄로 올린다 — 9.0.23 `toast(T(S_…), 세부)` 의 두 줄 알림을 이 판의 한 줄 띠로 (제목은 `{}` 없는 문구)
    fn two(&mut self, title: S, detail: core::fmt::Arguments<'_>) {
        let mut w = Cursor {
            b: &mut self.buf,
            n: 0,
        };
        let _ = w.write_str(tr(title));
        let _ = w.write_str(" ");
        let _ = w.write_fmt(detail);
        let n = w.n;
        self.post(n);
        (self.kind, self.split) = (shell::browse_ui::toast_kind(title), tr(title).len().min(n));
    }
    /// [`Self::two`] 와 같되 머리 글을 `title` 로 바꾼다 (알림 종류·색은 `like` 의 것). 9.0.23 언어 표에 없는 이 판의 말 (예: 하드 쪽 "마운트")
    fn two_as(&mut self, like: S, title: &str, detail: core::fmt::Arguments<'_>) {
        let mut w = Cursor {
            b: &mut self.buf,
            n: 0,
        };
        let _ = w.write_str(title);
        let _ = w.write_str(" ");
        let _ = w.write_fmt(detail);
        let n = w.n;
        self.post(n);
        (self.kind, self.split) = (shell::browse_ui::toast_kind(like), title.len().min(n));
    }
    /// 글을 그대로 올린다 (옛 `toast_s!`)
    fn s(&mut self, txt: &str) {
        let mut w = Cursor {
            b: &mut self.buf,
            n: 0,
        };
        let _ = w.write_str(txt);
        let n = w.n;
        self.post(n);
    }
    /// 지금 글
    fn text(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.n]).unwrap_or("")
    }
    /// 상태 불러오기 결과 (9.0.23 `st_loaded_toast`·`S_ST_LOAD_FAIL`): `r` = [`load_state`] 의 글, `name` = 파일 이름
    fn state_loaded(&mut self, r: &str, name: &str) {
        if r == tr(S::StLoaded) {
            self.two(S::St9Loaded, format_args!("{name}"));
        } else if r == tr(S::StLoadedPart) {
            self.two(S::St9Partial, format_args!("{name}"));
        } else {
            self.two(S::St9LoadFail, format_args!("{r}"));
        }
    }
    /// 저장 결과를 알림으로 (성공 = 이름. 실패 이유는 `capsave` 가 이미 쓰기 실패 띠로 올렸다 — 옛 `cap_done!`)
    fn saved(&mut self, r: (&str, Option<usize>), nm: &[u8]) {
        let (msg, nlen) = r;
        if let Some(n) = nlen
            && msg == tr(S::Saved)
        {
            let nm = core::str::from_utf8(&nm[..n]).unwrap_or("?");
            self.f(
                S::MbSavedAs,
                format_args!("{}", nm.rsplit('/').next().unwrap_or(nm)),
            );
        }
    }
    /// 길게 걸리는 쓰기 앞에서 띠를 바로 그려 올린다 (쓰는 동안 기계가 멈추므로 프레임을 기다리지 않음 — 옛 `toast_now!`)
    #[allow(clippy::too_many_arguments)]
    fn now(
        &mut self,
        s: S,
        t: &BspToken,
        back: &mut [u32],
        mn: &hal::uefi::gop::ModeNow,
        bgr: bool,
        direct: bool,
        gop: &Gop,
    ) {
        self.f(s, format_args!(""));
        let mut cv = overlay::Canvas {
            buf: &mut back[..(mn.w * mn.h) as usize],
            w: mn.w,
            h: mn.h,
            bgr,
        };
        let rc = self.draw(&mut cv, 1000);
        self.shown = true;
        if direct {
            hal::uefi::gop::direct_copy(mn, back, mn.w, rc);
        } else {
            gop.blt(t, back, mn.w, rc);
        }
    }
}

/// 기종별 기록에서 부팅 때 되살릴 것 가운데 설정(`Settings`)으로 못 옮기는 것 — 배터리 백업과 하드 이미지 경로
struct EnvBoot {
    /// 배터리 백업(RTC 블록 1~3 + S1985 RAM) 기록 (기계를 만든 뒤 되살림)
    cmos: Option<shell::envrec::Env>,
    /// 꽂을 하드 이미지 경로 (마스터, 슬레이브) — 빈 글 = 없음
    hd: [shell::envrec::CStr<{ shell::envrec::HD_PATH }>; 2],
}

/// 설정에 적어 둔 DHCP 임대를 네트워크에 넘길 모양으로 (`valid` = PC 시계로 기한이 남음)
fn last_lease(t: &BspToken, l: Option<settings::Lease>) -> Option<io_boot::LastLease> {
    l.map(|l| io_boot::LastLease {
        addr: io_boot::Manual {
            ip: l.ip,
            mask: l.mask,
            gw: l.gw,
            dns: l.dns,
        },
        valid: hal::uefi::get_time(t).is_some_and(|tm| settings::clock_secs(tm) < l.until),
    })
}

/// 지금 임대를 설정 칸에 적는다. 바뀌었으면 `true`. PC 시계는 주소가 바뀐 때와 1 분에 한 번만 읽는다.
/// 같은 주소를 갱신하며 계속 쓰면 기한이 절반 아래로 남을 때 새로 적는다
fn keep_lease(
    t: &BspToken,
    slot: &mut Option<settings::Lease>,
    (a, secs): (io_boot::Manual, u32),
    now_s: u64,
    seen: &mut (u64, [u8; 4]),
) -> bool {
    if seen.1 == a.ip && now_s < seen.0 + 60 {
        return false;
    }
    *seen = (now_s, a.ip);
    let Some(tm) = hal::uefi::get_time(t) else {
        return false;
    };
    let (now, secs) = (settings::clock_secs(tm), secs.max(3600));
    let new = settings::Lease {
        ip: a.ip,
        mask: a.mask,
        gw: a.gw,
        dns: a.dns,
        until: now.saturating_add(secs),
    };
    let stale = slot.is_none_or(|l| {
        (l.ip, l.mask, l.gw, l.dns) != (new.ip, new.mask, new.gw, new.dns)
            || l.until < now.saturating_add(secs / 2)
    });
    if stale {
        *slot = Some(new);
    }
    stale
}

/// 기종 `name` 의 기록을 `ini` 에 적용한다 (9.0.23 `env_apply`, 부팅과 시작 메뉴에서 기종을 바꿀 때). `changed` = 다른 기종으로 바꾼 것
fn env_boot(
    envs: &mut shell::envrec::EnvStore,
    ini: &mut Settings,
    name: &str,
    changed: bool,
    trpause: bool,
    keep: [&str; 2],
) -> EnvBoot {
    let plan = envs.plan(name, changed, trpause, keep);
    ini.apply_env(&plan);
    let mut hd = [shell::envrec::CStr::new(); 2];
    hd[0].set(plan.hd[0].as_bytes());
    hd[1].set(plan.hd[1].as_bytes());
    EnvBoot {
        cmos: plan.cmos.copied(),
        hd,
    }
}

/// 지금 상태를 설정 `cur` 에 모은다 (옛 `sync_cur!` — 자동 저장·끝낼 때 저장 앞에): 믹서·입력·화면 효과·아이콘·삽입 뒤 리셋·VDP 선택
fn sync_cur(
    cur: &mut Settings,
    mixer: &Mixer,
    inp: &inputdev::InputDevs,
    video: &shell::fx::Video,
    icons: &shell::status::Status,
    reset_after: (bool, bool, bool, bool, bool),
    vdp: &msx_core::vdp::Vdp<'_>,
) {
    mixer.store(cur);
    inp.store(&mut cur.input);
    cur.mouse_port = Some(inp.st.mouse_port);
    cur.video = video.to_cfg(icons.always);
    cur.hide_icons = Some(icons.off);
    (
        cur.reset_after_insert,
        cur.disk_reset_after_insert,
        cur.hd_reset_insert,
        cur.hd_reset_eject,
        cur.vhd_reset_insert,
    ) = (
        Some(reset_after.0),
        Some(reset_after.1),
        Some(reset_after.2),
        Some(reset_after.3),
        Some(reset_after.4),
    );
    (cur.vdp_cmd_timing, cur.sprite_hide, cur.sprite_nolimit) = (
        Some(vdp.progressive),
        Some(vdp.spr_hide),
        Some(vdp.spr_nolimit),
    );
}

/// 카트리지 SRAM·플래시 파일 이름의 재료 (9.0.23 `sram_decl`: 슬롯마다 `cart_path[n]`·`cart_special[n]`, `MSX_CART_SLOTS` 칸 모두): 슬롯마다 롬 파일 경로·특수 카트리지인지, 기종 이름
fn sram_src<'a>(
    rom: &'a [([u8; io_svc::PATH_MAX], usize); msx::CART_SLOTS],
    special: &[bool; msx::CART_SLOTS],
    machine: &'a str,
) -> shell::sramfile::Src<'a> {
    let rp = core::array::from_fn(|n| {
        core::str::from_utf8(&rom[n].0[..rom[n].1])
            .ok()
            .filter(|s| !s.is_empty())
    });
    shell::sramfile::Src {
        rom_path: rp,
        special: *special,
        machine,
    }
}

/// Gfx9000 (V9990) 특수 카트리지 kind — 9.0.23 저장 번호 158
const GFX9000_KIND: i16 = 58;

/// 상태 머리(`RFHD`)의 슬롯·테이프·칩·속도 칸을 지금 기계에서 다시 채운다 — 저장·불러오기 직전에 부른다
/// (대조 점검 28·29·35번: 9.0.23 `state_save_to` 는 저장하는 순간의 `cart_path`·`cart_special`·`cart_mapper`(모든 슬롯)·`tape_path`·`slot_expand`·`speed` 를 적음).
/// `kinds` = 슬롯마다 특수 카트리지 kind(`Specials::present_kinds`, 없으면 −1), `boot_sp` = 시작 때 `Specials` 에 적지 않고 꽂은 특수 카트리지(HBI-55·RS-232C·SCSI·Gfx9000),
/// `rom`·`special` = 슬롯마다 롬 경로·특수 카트리지인지(9.0.23 `cart_path`·`cart_special`), `tape` = 꽂은 카세트 파일
#[allow(clippy::too_many_arguments)]
fn fill_media(
    media: &mut shell::stfile::Media,
    m: &msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    kinds: &[i16; msx::CART_SLOTS],
    boot_sp: &[i16; msx::CART_SLOTS],
    rom: &[([u8; io_svc::PATH_MAX], usize); msx::CART_SLOTS],
    special: &[bool; msx::CART_SLOTS],
    tape: &str,
    scsi: Option<u8>,
    slot_expand: u8,
    speed: (u64, bool),
) {
    for n in 0..msx::CART_SLOTS.min(shell::stfile::CART_N) {
        let Some(c) = m.dev.slots.carts[n].as_ref() else {
            media.clear_slot(n);
            continue;
        };
        let kind = if kinds[n] >= 0 {
            kinds[n]
        } else if special[n] {
            boot_sp[n]
        } else {
            -1
        };
        if kind >= 0 {
            // 9.0.23 special_apply: cart_special[n] = sp_code(kind)
            media.set_special(
                n,
                msx_core::spcat::setting_of_kind(i32::from(kind)).clamp(0, 255) as u8,
            );
        } else if special[n] {
            media.set_cart(n, "", c.mapper as u8); // 종류를 모르는 특수 카트리지 — 매퍼로만 구별
        } else {
            let p = core::str::from_utf8(&rom[n].0[..rom[n].1]).unwrap_or("");
            media.set_cart(n, p.trim_start_matches(['\\', '/']), c.mapper as u8);
        }
    }
    media.set_tape(if m.dev.io.tape.loaded() {
        tape.trim_start_matches(['\\', '/'])
    } else {
        ""
    });
    media.v9968 = m.dev.video.vdp.v9968;
    media.fmtown = m.dev.ext.fmd.is_some();
    media.makoto = m.dev.ext.makoto.on;
    media.dual_psg = m.dev.ext.dual.on;
    media.gfx9000 = m.dev.video.v9.is_some();
    media.slot_expand = slot_expand;
    media.speed = speed.0.clamp(10, 1000) as u16;
    media.speed_max = speed.1;
    // 판 1 머리와 비교할 때의 슬롯 A 특수 카트리지 (그 판이 부팅 때 적던 규칙 그대로 — kind 값)
    media.old_special_a = if m.dev.mm_midi().is_some() {
        25
    } else if m.dev.rs232().is_some() {
        65
    } else if m.dev.hbi55_sram().is_some() {
        62
    } else if m.dev.ext.makoto.on {
        76
    } else if m.dev.ext.dual.on {
        75
    } else {
        scsi.filter(|&n| {
            m.dev.slots.carts[0].as_ref().is_some_and(|c| {
                matches!(
                    c.mapper,
                    Mapper::Gouda | Mapper::MegaScsi | Mapper::WaveScsi
                )
            }) && settings::is_scsi_special(n)
        })
        .unwrap_or_default()
    };
}

/// 상태를 `buf` 에 담는다: 파일 머리 + 껍데기 덩이(기종·매체) + 기계 덩이들. 담은 바이트 수, 못 담으면 알릴 글.
fn build_state(
    buf: &mut [u8],
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    media: &shell::stfile::Media,
) -> Result<usize, &'static str> {
    let mut n = msx_core::state::begin(buf).ok_or_else(|| tr(S::SaveFailMemory))?;
    let mut head = [0u8; 1024];
    let hl = media
        .encode(&mut head)
        .ok_or_else(|| tr(S::SaveFailTooBig))?;
    n += msx_core::state::put_chunk(
        &mut buf[n..],
        shell::stfile::TAG,
        shell::stfile::VER,
        &head[..hl],
    )
    .ok_or_else(|| tr(S::SaveFailMemory))?;
    n += msx_core::state::save_machine(m, &mut buf[n..]).ok_or_else(|| tr(S::SaveFailTooBig))?;
    Ok(n)
}

/// 시험판 기록: 녹음·녹화가 MSX 프레임마다 쓴 시간과, 끝낼 때 USB 에 쓰느라 MSX 가 선 시간
fn rec_note(what: &str, cost: (u64, u64, u64), save: u64, tsc_hz: u64) {
    let us = (tsc_hz / 1_000_000).max(1);
    bootlog::diag_note(format_args!(
        "rec {what}: {} frames, per frame avg {} us max {} us; save stopped MSX {} ms",
        cost.2,
        cost.0 / cost.2.max(1) / us,
        cost.1 / us,
        save / us / 1000
    ));
}

/// 만들고 있는 화면 저장: 담아 둔 화면을 프레임마다 조금씩 압축한다
#[derive(Clone, Copy)]
struct ShotJob {
    enc: msx_core::capture::PngEnc,
    /// 압축이 끝났으면 PNG 바이트 수
    len: Option<usize>,
}

/// 한 프레임에 화면 압축에 쓰는 시간
const SHOT_SLICE_US: u64 = 3000;

/// 뒤에서 쓰던 저장(상태·화면·녹음·녹화)이 끝났으면 결과 글을 한 번 띄운다
fn state_say(job: &mut Option<stsave::StSave>, toast: &mut Toast) {
    let Some(r) = job.as_mut().and_then(stsave::StSave::announce) else {
        return;
    };
    match job.as_ref() {
        Some(j) if j.capture().is_some() => {
            if let Some(what) = j.capture()
                && r.report(what, j.name())
            {
                toast.f(S::MbSavedAs, format_args!("{}", j.name()));
            }
        }
        Some(j) if r == usbmenu::SaveRes::Saved => {
            toast.two(S::St9Saved, format_args!("{}", j.name()))
        }
        _ => toast.two(S::St9SaveFail, format_args!("{}", r.text())),
    }
}

/// 상태 저장 시작: 지금 상태를 저장 버퍼에 담고 쓰기를 건다(끝을 기다리지 않음). 못 걸면 알릴 글
#[allow(clippy::too_many_arguments)]
fn state_save_start(
    job: &mut Option<stsave::StSave>,
    t: &BspToken,
    st: &mut dyn usbmenu::Vol,
    tsc_hz: u64,
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    media: &shell::stfile::Media,
    path: &str,
) -> Result<(), &'static str> {
    if job.is_none() {
        *job = stsave::StSave::new(t);
    }
    let job = job.as_mut().ok_or_else(|| tr(S::NoMemory))?;
    let n = build_state(job.buffer(), m, media)?;
    job.start(st, tsc_hz, path, n, m.frame)
        .map_err(usbmenu::SaveRes::text)
}

/// 뒤에서 쓰는 상태 저장의 한 걸음 (넘겨받은 USB, 없으면 펌웨어 볼륨)
fn state_step(
    job: &mut Option<stsave::StSave>,
    usb: Option<&mut io_boot::Storage>,
    fwv: &mut Option<&'static mut fwvol::FwVols>,
    tsc_hz: u64,
    frame: u64,
) {
    let Some(j) = job.as_mut().filter(|j| j.busy()) else {
        return;
    };
    let vol: Option<&mut dyn usbmenu::Vol> = match usb {
        Some(s) => Some(s as &mut dyn usbmenu::Vol),
        None => fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
    };
    if let Some(v) = vol {
        j.step(v, tsc_hz, frame);
    }
}

/// 상태 파일은 늘 부팅 볼륨(0 번)에 있다: 파일 관리자·메뉴에서 다른 USB 를 골라 두었어도 거기서 읽고 되돌린다
fn on_boot_vol<R>(st: &mut dyn usbmenu::Vol, f: impl FnOnce(&mut dyn usbmenu::Vol) -> R) -> R {
    let back = st.vol_cur();
    st.vol_select(0);
    let r = f(st);
    st.vol_select(back);
    r
}

/// 새 상태 파일 경로 `States/stateNNNN.sta` (9.0.23 `next_free_name`: 폴더를 만들고 아직 없는 번호)
fn state_next_path(
    st: &mut dyn usbmenu::Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
) -> Option<shell::stfile::Path> {
    on_boot_vol(st, |st| {
        let _ = st.mkdir(tsc_hz, shell::stfile::DIR, scratch);
        let n = st.list(tsc_hz, shell::stfile::DIR, scratch)?;
        shell::stfile::next_free(&scratch[..n.min(scratch.len())])
    })
}

/// 불러오기 창의 목록: `States` 의 .sta 와 파일 머리의 기종 이름 (9.0.23 `open_state_list`)
fn state_list(st: &mut dyn usbmenu::Vol, tsc_hz: u64, scratch: &mut [u8]) -> shell::stfile::StList {
    on_boot_vol(st, |st| {
        let n = st.list(tsc_hz, shell::stfile::DIR, scratch).unwrap_or(0);
        let mut list = shell::stfile::StList::collect(&scratch[..n.min(scratch.len())]);
        for i in 0..list.items().len() {
            let Some(e) = list.item_mut(i) else { break };
            let path = shell::stfile::Path::new(e.name());
            if let Some(k) = st.read(tsc_hz, 3, path.as_str(), 0, 2048, scratch) {
                e.set_head(&scratch[..k.min(scratch.len())]);
            }
        }
        list
    })
}

/// [`reinsert_media`] 가 만지는 `App` 밖의 것들
struct Reins<'r> {
    cart_buf: &'r mut [u8],
    arc: &'r mut arcio::ArcSlot,
    rt_bufs: &'r mut Option<(&'static mut [u8], &'static mut [u8])>,
    rt_dbs: &'r mut Option<cartio::LoadedDbs>,
    ini: &'r Settings,
    vhd_on: &'r mut bool,
    prof: &'r mut Profile<'static>,
    native_sub: [i32; 4],
    slot_exp: &'r mut u8,
    slot_expanded: &'r mut bool,
    len_a: &'r mut usize,
    len_b: &'r mut usize,
    name: &'r str,
    disk_write: bool,
}

/// 특수 카트리지 설정 번호 → 종류
fn special_by_code(code: u8) -> Option<&'static msx_core::spcat::SpCart> {
    (0..128)
        .find(|&k| msx_core::spcat::setting_of_kind(k) == i32::from(code))
        .and_then(msx_core::spcat::by_kind)
}

/// [`put_cart`] 가 쓰는 자리
struct PutCart<'r> {
    cart_buf: &'r mut [u8],
    arc: &'r mut arcio::ArcSlot,
    rt_bufs: &'r mut Option<(&'static mut [u8], &'static mut [u8])>,
    rt_dbs: &'r mut Option<cartio::LoadedDbs>,
    ini: &'r Settings,
    vhd_on: &'r mut bool,
    name: &'r str,
}

/// 빈 칸 `n` 에 카트리지 하나를 다시 꽂고 SRAM 을 읽는다: `special` 이 0 이 아니면 특수 카트리지, 아니면 롬 파일 `path`. 꽂았으면 true
#[allow(clippy::too_many_arguments)]
fn put_cart<'a>(
    app_m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    cs: &mut Cart<'a>,
    sc: Option<&mut cartio::SramCtl>,
    t: &BspToken,
    tsc_hz: u64,
    st: &mut dyn usbmenu::Vol,
    scratch: &mut [u8],
    x: &mut PutCart<'_>,
    n: usize,
    special: u8,
    path: &str,
    forced: Option<Mapper>,
) -> bool {
    if special != 0 {
        let Some(sp) = special_by_code(special).filter(|sp| sp.how != msx_core::spcat::SPK_MMEDIA)
        else {
            return false;
        };
        if !App::hd_cart_put(app_m, cs, t, tsc_hz, x.rt_bufs, x.ini, x.vhd_on, n, sp, st) {
            return false;
        }
    } else {
        if path.is_empty() {
            return false;
        }
        let size = if shell::menu::is_zip(path) {
            usbmenu::size_path(st, tsc_hz, scratch, path)
                .and_then(|s| arcio::open(t, x.arc, st, tsc_hz, scratch, path, s as usize))
                .and_then(|a| cartio::rom_from_arc(a, 0, x.cart_buf))
        } else {
            usbmenu::read_path(st, tsc_hz, scratch, path, x.cart_buf)
        };
        let Some(size) = size else { return false };
        let ldb = *x
            .rt_dbs
            .get_or_insert_with(|| cartio::load_dbs(t, st, tsc_hz));
        let Ok(ch) = cs.specials.insert_rom(
            app_m,
            n,
            &ldb.dbs(),
            ldb.usr,
            path,
            &x.cart_buf[..size],
            forced,
        ) else {
            return false;
        };
        let k = path.len().min(io_svc::PATH_MAX);
        cs.sram_rom[n].0[..k].copy_from_slice(&path.as_bytes()[..k]);
        cs.sram_rom[n].1 = k;
        cs.sram_special[n] = ch.disk_if.is_some();
        if ch.disk_if.is_some() {
            return true;
        }
    }
    if let Some(sc) = sc {
        let _ = sc.load_slot(
            app_m,
            n,
            &sram_src(&cs.sram_rom, &cs.sram_special, x.name),
            st,
            tsc_hz,
        );
    }
    true
}

/// 카트리지 슬롯 1·2 가 놓인 기본 슬롯 (슬롯 번호가 작은 쪽이 1 — `msx::expand_state` 와 같은 차례)
fn expand_units(prof: &msx_core::profile::Profile<'_>) -> [Option<usize>; 2] {
    let mut out = [None; 2];
    let mut k = 0;
    for ps in 0..4 {
        if k < 2 && prof.ext_slot.contains(&(ps as i32)) {
            out[k] = Some(ps);
            k += 1;
        }
    }
    out
}

/// 파일(묶음이면 그 안의 `exts` 첫 파일)을 새로 잡은 메모리에 읽는다 (`spare` = 뒤에 남길 자리). 내용 크기까지
#[allow(clippy::too_many_arguments)]
fn media_file(
    t: &BspToken,
    st: &mut dyn usbmenu::Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    arc: &mut arcio::ArcSlot,
    path: &str,
    exts: &str,
    spare: usize,
) -> Option<(&'static mut [u8], usize)> {
    let size = usize::try_from(usbmenu::size_path(st, tsc_hz, scratch, path)?)
        .ok()
        .filter(|&n| n > 0)?;
    if shell::menu::is_zip(path) {
        let a = arcio::open(t, arc, st, tsc_hz, scratch, path, size)?;
        let mut ni = [msx_core::zipx::NameInfo::EMPTY; 64];
        if a.names(exts, &mut ni) == 0 {
            return None;
        }
        let n = usize::try_from(ni[0].usize)
            .ok()
            .filter(|&n| (1..=shell::menu::ARC_FILE_MAX).contains(&n))?;
        let buf = hal::uefi::alloc_pages(t, n + spare, false)?;
        (a.extract_nth(exts, 0, &mut buf[..n]).ok() == Some(n)).then_some((buf, n))
    } else {
        let buf = hal::uefi::alloc_pages(t, size + spare, false)?;
        usbmenu::read_file(st, tsc_hz, path, size, scratch, &mut buf[..size]).then_some((buf, size))
    }
}

/// 카세트에 녹음할 수 있는 여유 (`usbmenu` 의 보통 `.cas` 와 같음)
const TAPE_SPARE: usize = 64 << 10;

/// 상태 불러오기 앞에서 매체를 저장 때와 같게 (9.0.23 `state_load_from` 의 "2. 매체를 저장 때와 같게, 리셋 없이" — `st_cart_reinsert`·`insert_disk_file`·`tape_load_file`).
/// 필요한 파일이 하나라도 없으면 아무것도 바꾸지 않고 `false`. 하드 디스크는 다시 꽂지 않는다 ([`shell::stfile::Media::reinsert_plan`] 이 `None`)
#[allow(clippy::too_many_arguments)]
fn reinsert_media<'a>(
    app_m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    cs: &mut Cart<'a>,
    mut sc: Option<&mut cartio::SramCtl>,
    cur: &mut Settings,
    t: &BspToken,
    tsc_hz: u64,
    st: &mut dyn usbmenu::Vol,
    scratch: &mut [u8],
    plan: &shell::stfile::Reinsert,
    head: &shell::stfile::Media,
    x: &mut Reins<'_>,
) -> bool {
    let slots = msx::CART_SLOTS.min(shell::stfile::CART_N);
    // 먼저 필요한 것이 다 있는지
    for n in (0..slots).filter(|&n| plan.cart[n]) {
        let ok = match head.special[n] {
            0 => {
                head.cart(n).is_empty()
                    || usbmenu::size_path(st, tsc_hz, scratch, head.cart(n)).is_some()
            }
            code => special_by_code(code).is_some_and(|sp| sp.how != msx_core::spcat::SPK_MMEDIA),
        };
        if !ok {
            return false;
        }
    }
    let wanted = [
        (plan.disk[0], head.disk_a()),
        (plan.disk[1], head.disk_b()),
        (plan.tape, head.tape()),
    ];
    if wanted
        .iter()
        .any(|&(d, p)| d && !p.is_empty() && usbmenu::size_path(st, tsc_hz, scratch, p).is_none())
    {
        return false;
    }
    // 뺄 카트리지 (SRAM 의 바뀐 내용 먼저)
    for n in (0..slots).filter(|&n| plan.cart[n]) {
        if app_m.dev.slots.carts[n].is_some() {
            if let Some(sc) = sc.as_deref_mut()
                && (msx_core::persist::cart_dirty(app_m, n) || sc.busy())
            {
                let _ = sc.save_cart(
                    app_m,
                    n,
                    tsc_hz,
                    &sram_src(&cs.sram_rom, &cs.sram_special, x.name),
                    st,
                );
            }
            cs.specials.eject(app_m, n);
        }
        cs.sram_rom[n] = ([0u8; io_svc::PATH_MAX], 0);
        cs.sram_special[n] = false;
    }
    if plan.expand {
        let (a, _) = apply_expand(app_m, x.prof, x.native_sub, head.slot_expand);
        (cur.slot_expand, *x.slot_exp, *x.slot_expanded) =
            (Some(a), a, msx::expand_state(x.prof) != 0);
    }
    for n in (0..slots).filter(|&n| plan.cart[n]) {
        // 9.0.23 `.sta` 의 매퍼 번호는 체계가 달라 롬을 보고 정한다
        let forced = if head.ver == 0 {
            None
        } else {
            Mapper::from_number(u32::from(head.cart_mapper[n]))
        };
        let mut pc = PutCart {
            cart_buf: &mut *x.cart_buf,
            arc: &mut *x.arc,
            rt_bufs: &mut *x.rt_bufs,
            rt_dbs: &mut *x.rt_dbs,
            ini: x.ini,
            vhd_on: &mut *x.vhd_on,
            name: x.name,
        };
        let _ = put_cart(
            app_m,
            cs,
            sc.as_deref_mut(),
            t,
            tsc_hz,
            st,
            scratch,
            &mut pc,
            n,
            head.special[n],
            head.cart(n),
            forced,
        );
    }
    // 디스크
    for (d, path) in [head.disk_a(), head.disk_b()].into_iter().enumerate() {
        if !plan.disk[d] || app_m.dev.media.fdc_kind == 0 {
            continue;
        }
        let _ = app_m.dev.media.fdc.eject(d);
        let (dst, len) = if d == 0 {
            (&mut cs.pick_name, &mut *x.len_a)
        } else {
            (&mut cs.pick_name_b, &mut *x.len_b)
        };
        *len = 0;
        if !path.is_empty()
            && let Some((buf, n)) = media_file(
                t,
                st,
                tsc_hz,
                scratch,
                x.arc,
                path,
                shell::menu::ARC_DISK,
                0,
            )
        {
            app_m.dev.media.fdc.insert(
                d,
                &mut buf[..n],
                !x.disk_write || usbmenu::read_only_path(path),
            );
            let k = path.len().min(dst.len());
            dst[..k].copy_from_slice(&path.as_bytes()[..k]);
            *len = k;
        }
    }
    // 카세트
    if plan.tape {
        app_m.dev.io.tape.insert(None, 0);
        cs.tape_name.1 = 0;
        let path = head.tape();
        if !path.is_empty()
            && let Some((buf, n)) = media_file(
                t,
                st,
                tsc_hz,
                scratch,
                x.arc,
                path,
                shell::menu::ARC_TAPE,
                TAPE_SPARE,
            )
        {
            app_m.dev.io.tape.insert(Some(buf), n);
            let k = path.len().min(cs.tape_name.0.len());
            cs.tape_name.0[..k].copy_from_slice(&path.as_bytes()[..k]);
            cs.tape_name.1 = k;
        }
    }
    true
}

/// 9.0.23 `.sta` 가져오기 (S-4): 같은 기종·같은 매체일 때만 (카트리지·디스크·테이프는 부르기 전에 [`reinsert_media`] 가 다시 꽂음 —
/// 그래도 `FEHD` 의 기종·`cart_path`·`cart_special`·`disk_path`·`tape_path`·`hd_path` 가 지금과 다르면 가져오지 않는다, [`shell::stfile::Media::same_c`]).
/// 맞으면 `msx_core::state_c::import` 로 필드 이름으로 맞춰 덮는다. 결과 글과, 가져왔으면 그 머리(속도를 되살릴 것).
fn import_c_state(
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    media: &shell::stfile::Media,
    file: &[u8],
) -> (&'static str, Option<shell::stfile::Media>) {
    let Some(head) = msx_core::state_c::c_header(file).map(shell::stfile::Media::from_c_fehd)
    else {
        return (tr(S::StFailMachine), None); // 9.0.23: FEHD 가 없거나 판이 다르면 "not a state file"
    };
    if !media.same_c(&head) {
        return (tr(S::StFailMedia), None);
    }
    let head = Some(head);
    let mut tmp = [0u8; 16384];
    match msx_core::state_c::import(m, file, &mut tmp) {
        Ok(r) if r.skipped == 0 => (tr(S::StLoaded), head),
        Ok(_) => (tr(S::StLoadedPart), head),
        Err(_) => (tr(S::StFailMachine), None),
    }
}

/// 슬롯 확장을 기계에 적용 (9.0.23 `expand_apply`·`state_load_from` 의 `msx_set_expand(M, slot_expand)` 가 받는 길): 못 받으면 0(기종 기본)으로 되돌린다.
/// 돌려주는 것 = (적용된 delta, 못 받아 되돌렸는가). 꽂힌 카트리지는 [`msx::set_expand`] 가 모두 뺀다 — SRAM·특수 카트리지 정리는 부르는 쪽
fn apply_expand(
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    prof: &mut msx_core::profile::Profile<'_>,
    native: [i32; 4],
    want: u8,
) -> (u8, bool) {
    if msx::set_expand(m, prof, native, want).is_ok() {
        (want, false)
    } else {
        let _ = msx::set_expand(m, prof, native, 0);
        (0, true)
    }
}

/// 상태 파일을 `buf` 에 읽는다. 파일 크기, 못 읽으면 알릴 글
fn read_state(
    st: &mut dyn usbmenu::Vol,
    tsc_hz: u64,
    scratch: &mut [u8],
    buf: &mut [u8],
    path: &str,
) -> Result<usize, &'static str> {
    let back = st.vol_cur();
    st.vol_select(0); // 상태 파일은 부팅 볼륨
    let from = hal::time::tsc();
    let size = usbmenu::file_size(st, tsc_hz, scratch, path);
    let ok = size.is_some_and(|s| {
        s as usize <= buf.len() && usbmenu::read_file(st, tsc_hz, path, s as usize, scratch, buf)
    });
    st.vol_select(back);
    // 시험판 기록: 상태 불러오기의 파일 읽기가 본체를 얼마나 세우는지
    bootlog::diag_note(format_args!(
        "state: read \"{path}\" {} bytes took {} ms",
        size.unwrap_or(0),
        (hal::time::tsc() - from) / (tsc_hz / 1000).max(1)
    ));
    let Some(size) = size else {
        return Err(tr(S::StEmpty));
    };
    if !ok {
        return Err(tr(S::StFailRead));
    }
    Ok(size as usize)
}

/// 상태 파일에 적힌 기종·매체 (R 의 상태 또는 9.0.23 `.sta`)
fn state_head(file: &[u8]) -> Option<shell::stfile::Media> {
    match msx_core::state::find_chunk(file, shell::stfile::TAG) {
        Some((ver, head)) => Some(shell::stfile::Media::decode(head, ver)),
        None if file.starts_with(msx_core::state_c::MAGIC_C) => {
            msx_core::state_c::c_header(file).map(shell::stfile::Media::from_c_fehd)
        }
        None => None,
    }
}

/// 상태 불러오기: 같은 기종·매체일 때만(기계 상태는 롬·디스크 내용을 담지 않음 — 다른 카트리지·디스크·테이프는 부르기 전에 [`reinsert_media`] 가 다시 꽂음).
/// 결과 글과, 불러왔으면 파일 머리(속도를 되살릴 것 — 9.0.23 `state_load_from` 끝).
fn load_state<'a>(
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    media: &shell::stfile::Media,
    file: &[u8],
) -> (&'static str, Option<shell::stfile::Media>) {
    let Some((ver, head)) = msx_core::state::find_chunk(file, shell::stfile::TAG) else {
        if file.starts_with(msx_core::state_c::MAGIC_C) {
            return import_c_state(m, media, file);
        }
        return (tr(S::StFailNotR), None);
    };
    let head = shell::stfile::Media::decode(head, ver);
    // 저장 때의 VDP 종류(V9968 인가)가 지금과 다르면 파일에 맞춰 바꾼 뒤 읽는다 (설정은 그대로).
    // 기종·매체 검사를 **먼저** 하고(기계를 건드리지 않음) 통과했을 때만 VDP 를 바꾼다 — 거절될 파일이 실행 중인 VDP 를 초기화하면 안 되므로.
    // (VDP 를 먼저 바꾸고 실패 때 되돌리는 길은 되돌리기도 `Vdp::reset` 이라 상태를 못 살림 → 미리 검사하는 쪽이 더 안전)
    let Some(change_vdp) = media.load_plan(&head, msx::can_set_vdp_v9968(m, head.v9968)) else {
        return (tr(S::StFailMedia), None);
    };
    if change_vdp && !msx::set_vdp_v9968(m, head.v9968) {
        return (tr(S::StFailMedia), None);
    }
    match msx_core::state::load_machine(m, file) {
        Ok(r) if r.skipped == 0 => (tr(S::StLoaded), Some(head)),
        Ok(_) => (tr(S::StLoadedPart), Some(head)),
        Err(_) => (tr(S::StFailMachine), None),
    }
}

/// 불러온 머리의 속도를 되살린다 (9.0.23 `state_load_from`: `if (h->speed >= 10 && h->speed <= 1000) { speed = h->speed; speed_max = h->speed_max != 0; }` — 대조 점검 35번)
fn restore_speed(head: &shell::stfile::Media, speed_pct: &mut u64, speed_max: &mut bool) -> bool {
    if (10..=1000).contains(&head.speed) {
        *speed_pct = u64::from(head.speed);
        *speed_max = head.speed_max;
        true
    } else {
        false
    }
}

/// 파일을 쓸 곳: 넘겨받은 USB, 없으면 펌웨어 볼륨 (옛 매크로 `with_sink!`·`with_tool_host!` 가 안에서 하던 일)
fn vol_of<'a>(
    usbio: &'a mut Option<io_boot::Storage>,
    fwv: &'a mut Option<&'static mut fwvol::FwVols>,
) -> Option<&'a mut dyn usbmenu::Vol> {
    match usbio.as_mut() {
        Some(s) => Some(s as &mut dyn usbmenu::Vol),
        None => fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
    }
}

/// 파일을 쓸 곳을 열어 `body` 를 한다 → (결과 글, 이름 길이). 못 열면 알림 띠에 올리고 실패 글 (옛 매크로 `with_sink!`)
fn with_sink(
    t: &BspToken,
    tsc_hz: u64,
    vol: Option<&mut dyn usbmenu::Vol>,
    cap_scratch: &mut Option<&'static mut [u8]>,
    what: shell::wnote::What,
    bg: Option<&mut stsave::StSave>,
    body: impl FnOnce(&mut capsave::Sink<'_>) -> (&'static str, Option<usize>),
) -> (&'static str, Option<usize>) {
    if cap_scratch.is_none() {
        *cap_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
    }
    match (cap_scratch.as_deref_mut(), vol) {
        (Some(sbuf), Some(st)) => body(&mut capsave::Sink {
            st,
            tsc_hz,
            scratch: sbuf,
            bg,
        }),
        (None, _) => {
            shell::wnote::post(what, shell::wnote::Fail::Memory);
            (tr(S::SaveFailMemory), None)
        }
        (_, None) => {
            shell::wnote::post(what, shell::wnote::Fail::Usb);
            (tr(S::SaveFailNoUsb), None)
        }
    }
}

/// 도구 창·프린터·BASIC 변환이 쓰는 USB 길 (UI-2): 저장소를 잠깐 빌려 `body` 를 한다. 없으면 모든 일이 실패하는 길(창이 이유를 알림) (옛 매크로 `with_tool_host!`)
fn with_tool_host<R>(
    vol: Option<&mut dyn usbmenu::Vol>,
    tsc_hz: u64,
    scratch: &mut [u8],
    media_busy: bool,
    ejected: &mut u32,
    body: impl FnOnce(&mut dyn shell::toolwin::ToolHost) -> R,
) -> R {
    match vol {
        Some(v) => body(&mut toolhost::VolHost::new(
            v, tsc_hz, scratch, media_busy, ejected,
        )),
        None => body(&mut toolhost::NoVol),
    }
}

/// 넣어 둔 디스크·하드 이미지가 있는가 — 도구 창의 USB 안전 제거가 부팅 USB 밖의 것까지 막는 데 씀
fn media_in_use<A, B>(hard: &Option<A>, disk_sync: &Option<B>, len_a: usize, len_b: usize) -> bool {
    hard.is_some() || disk_sync.is_some() || len_a > 0 || len_b > 0
}

/// 하드 이미지 영상(가상 하드 이미지 길)이 켜져 있고 USB 가 있으면 기계에 섹터 읽기 길을 달고, 아니면 뗀다 (옛 매크로 `img_io_sync!`)
fn img_io_sync(
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    hard_on: bool,
    usb: Option<&mut io_boot::Storage>,
    tsc_hz: u64,
) {
    match (hard_on && m.dev.media.vhd.img.on, usb) {
        (true, Some(s)) => {
            if m.dev.media.img_io.is_none() {
                m.dev.media.img_io = Some(usbmenu::img_sectors(s as *mut io_boot::Storage, tsc_hz));
            }
        }
        _ => m.dev.media.img_io = None,
    }
}

/// 9.0.23 `vhd_any`: 가상 하드 폴더(VhdDir1~6)가 하나라도 연결됨 (하드 이미지와 가상 하드는 둘 중 하나만 — 옛 매크로 `vhd_any!` 의 몸통)
fn vhd_any(ini: &Settings) -> bool {
    (0..msx_core::vhd::VHD_N).any(|i| ini.vhd_dir(i).is_some())
}

/// `vhd_pick_open` 이 쓰는 `App` 의 필드들 (펌웨어 볼륨 `st` 가 `app.link.fwv` 를 빌려 쥔 채 불러야 해서 `App` 째로는 못 빌림)
/// 하드용 카트리지(Sunrise·NEXTOR2.X·NEXTOR3.X)를 꽂을 빈 슬롯이 없을 때 알림 (9.0.23 `S_NO_FREE_SLOT`) — 무엇을 하면 되는지까지
fn no_slot_toast(toast: &mut Toast) {
    toast.two_as(
        S::MbHdNoFreeSlot,
        shell::browse_ui::pick(
            "빈 카트리지 슬롯이 없어 하드용 카트리지를 꽂을 수 없습니다:",
            "No free cartridge slot for the hard disk cartridge:",
            "空きスロットがないため、ハード用カートリッジを挿せません:",
        ),
        format_args!(
            "{}",
            shell::browse_ui::pick(
                "슬롯 하나를 비워 주세요",
                "empty one slot first",
                "スロットを一つ空けてください"
            )
        ),
    );
}

struct VhdPick<'p, 'a, 'm> {
    want_vhd: Option<u8>,
    toast: &'p mut Toast,
    m: &'p msx_core::machine::Machine<'a, msx::Msx<'m, ()>>,
    cur: &'p mut Settings,
}

/// 가상 하드 폴더 고르기 창(`want.vhd`)의 결과를 설정에 반영하고, USB 를 놓은 뒤 할 일(`VhdJob`)을 돌려준다 (9.0.23 `vb_key_i`·`vb_save`): 폴더만 받고 다른 고른 것(디스크 B·카세트·하드 이미지)은 버림.
/// (`st` 가 `app.link.fwv` 를 빌려 쥐고 있어 `App` 메서드로는 못 부른다 — 필요한 필드만 `VhdPick` 으로 따로 받음) 설정(`ini`·`cur`)은 여기서 바꾸고, USB 를 쓰는 연결·끊기는 `st` 를 놓은 뒤 `vhd_job_finish` 에서 (옛 `main_loop` 안 `if let Some(di) = app.want.vhd`)
fn vhd_pick_open(
    p: VhdPick<'_, '_, '_>,
    t: &BspToken,
    tsc_hz: u64,
    st: &mut dyn usbmenu::Vol,
    ini: &mut Settings,
    rt_bufs: &mut Option<(&'static mut [u8], &'static mut [u8])>,
    nex: &mut usbmenu::Extra,
) -> Option<VhdJob> {
    let mut vhd_job: Option<VhdJob> = None;
    if let Some(di) = p.want_vhd {
        let di = usize::from(di);
        (nex.tape, nex.disk_b, nex.hard) = (None, None, None);
        if nex.vhd_del {
            vhd_job = ini.vhd_dir(di).map(|_| (di, true, None));
        } else if let Some(pl) = nex.vhd.take() {
            let pv = core::str::from_utf8(&nex.path_v[..pl]).unwrap_or("");
            let mut dn = [0u8; settings::VHD_DIR_MAX];
            match shell::menu::vhd_dir_of(pv, nex.vol_v, &mut dn) {
                None => p.toast.two(S::MbVhdLong, format_args!("{pv}")), // VMFolder 밖이거나 이름이 너무 김 (9.0.23 `vb_rel` 실패·96 바이트 이상)
                Some(n) => {
                    let d = core::str::from_utf8(&dn[..n]).unwrap_or("");
                    let held = (0..msx_core::vhd::VHD_N).find(|&j| ini.vhd_dir(j) == Some(d));
                    if let Some(l) = held.filter(|&l| l != di || p.m.dev.vhd_geometry(di).is_some())
                    {
                        // 이미 잡힌 폴더 (9.0.23 `vb_save` 의 `vb_letter_of`·Ins 줄): 다른 드라이브면 못 씀, 이 드라이브에 올라와 있으면 이미 연결됨.
                        // 이 드라이브에 설정돼 있어도 용량이 모자라 못 올라온 폴더는 (설정 창에서 용량을 올려 저장한 것) 새 용량으로 다시 연결한다
                        if l != di {
                            p.toast.two_as(
                                S::MbVhdTaken,
                                shell::browse_ui::pick(
                                    "이미 다른 드라이브에 마운트된 폴더입니다:",
                                    "Folder is already mounted on another drive:",
                                    "すでに別のドライブにマウントされているフォルダです:",
                                ),
                                format_args!("{d}"),
                            );
                        } else {
                            p.toast.two_as(
                                S::MbVhdConn,
                                shell::browse_ui::pick(
                                    "이미 마운트되어 있습니다:",
                                    "Already mounted:",
                                    "すでにマウントされています:",
                                ),
                                format_args!("{d}"),
                            );
                        }
                    } else if held.is_none() && !ini.set_vhd_dir(di, d) {
                        p.toast.two(S::MbVhdLong, format_args!("{pv}"));
                    } else {
                        p.cur.set_vhd_dir(di, d);
                        let (mb, kd) = msx_core::vhd::cfg_parse(&nex.cfg_v[..nex.cfg_len]);
                        ini.vhd_size[di] = (mb as u16, kd as u8);
                        p.cur.vhd_size[di] = ini.vhd_size[di];
                        let mut ask = None;
                        {
                            // 폴더 안 NEXTOR.SYS 의 버전을 읽는다 (9.0.23 `vhd_connect` 는 카트리지가 없을 때 고르기 창의 포인트로만 씀).
                            // 카트리지가 없거나, 꽂힌 판(2.X·3.X)이 폴더와 다르면 맞는 판을 꽂는다 — 다른 판 커널로는 NEXTOR.SYS 를 못 읽어 BASIC 으로 빠짐
                            if rt_bufs.is_none() {
                                *rt_bufs = hal::uefi::alloc_pages(t, msx::ROM_MAX, false)
                                    .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                            }
                            let mut ver = 0u8;
                            if let Some((_, sb)) = rt_bufs.as_mut()
                                // 설정 파일 경로의 구분 글자는 길마다 다르다 (고르기 창 = '/', 새로 만든 하드 폴더(설정 창 저장) = '\')
                                && let Some(cut) = pv.rfind(['/', '\\'])
                            {
                                let (dir, sep) = (&pv[..cut], &pv[cut..=cut]);
                                let mut np = PathBuf::new();
                                np.push(dir).push(sep).push("NEXTOR.SYS");
                                let mut nb = [0u8; 8192];
                                if let Some(k) = usbmenu::read_path_head(
                                    &mut *st,
                                    tsc_hz,
                                    &mut sb[..],
                                    np.as_str(),
                                    &mut nb,
                                ) {
                                    ver = shell::hdprobe::nextor_ver_scan(&nb[..k]);
                                }
                                // NEXTOR.SYS 없이 MSX-DOS(MSXDOS2.SYS·MSXDOS.SYS)만 든 폴더: MSX2 이상이면 IDE (Sunrise) 와 NEXTOR2.X 중 무엇으로 부팅할지 묻는다 (4, 마스터님과 정함).
                                // Sunrise 롬의 MSX-DOS2 커널은 MSXDOS2.SYS 가 없으면 MSXDOS.SYS 로 부팅. MSX1 은 Sunrise 를 못 꽂아 NEXTOR2.X
                                if ver == 0 {
                                    let v = if p.m.dev.video.vdp.v9938 { 4 } else { 2 };
                                    for (f, v) in [("MSXDOS2.SYS", v), ("MSXDOS.SYS", v)] {
                                        let mut mp = PathBuf::new();
                                        mp.push(dir).push(sep).push(f);
                                        if usbmenu::read_path_head(
                                            &mut *st,
                                            tsc_hz,
                                            &mut sb[..],
                                            mp.as_str(),
                                            &mut nb[..16],
                                        )
                                        .is_some()
                                        {
                                            ver = v;
                                            break;
                                        }
                                    }
                                }
                            }
                            let ide = p.m.dev.vhd_ide_on();
                            note(
                                t,
                                format_args!(
                                    "vhd probe: [{pv}] vol {} ver {ver} ide {ide} on {}\n",
                                    nex.vol_v,
                                    p.m.dev.vhd_on()
                                ),
                            );
                            if ver == 4
                                || (ide && matches!(ver, 2 | 3))
                                || (!ide && !p.m.dev.vhd_on())
                                || (matches!(ver, 2 | 3) && (ver == 3) != p.m.dev.media.vhd.v3)
                            {
                                // IDE (Sunrise) 판에서 NEXTOR.SYS 폴더를 더하면 그 판의 Nextor 카트리지로 바꿈
                                ask = Some(ver);
                            }
                        }
                        vhd_job = Some((di, false, ask));
                    }
                }
            }
        }
    }
    vhd_job
}

/// X86 Multimedia 의 USB 직접 접근·USB MP3 재생·가상 하드 폴더: 넘겨받은 부팅 USB 의 파일 서비스를 실제 USB 로 단다 (시작 때와 실행 중 가상 하드 카트리지 꽂기가 같은 길, 옛 매크로 `usb_host_attach!`).
/// 하드디스크의 옛 캐시 길(`hard`)을 쓰는 동안에도 단다: 기다리는 `UsbDirect::wait` 가 꺼낸 남의 완료(하드 캐시의 읽기 자료 포함)를 버리지 않고 임자에게 넘긴다(`shell::doneroute`, 78번 결과 11).
/// `loud` = 콘솔 줄을 찍는가 (시작 때만 — 실행 중에는 화면을 어지럽히지 않음). 이미 달려 있거나 새로 달았으면 `true`
fn usb_host_attach(
    t: &BspToken,
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    usbio: &mut Option<io_boot::Storage>,
    fwv: &mut Option<&'static mut fwvol::FwVols>,
    tsc_hz: u64,
    fw_host_p: &mut Option<*mut fwvol::FwUsbHost>,
    loud: bool,
) -> bool {
    let mut attached = m.dev.has_usb_host();
    if attached {
    } else if let Some(sp) = usbio.as_mut().map(|s| s as *mut io_boot::Storage)
        && let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false)
        && let Some(hp) = hal::uefi::alloc_pages(t, core::mem::size_of::<usbdirect::UsbDirect>() + 64, false)
        // 방금 따로 잡은 페이지(정렬 4 KiB, 크기 충분)에 한 번만 놓고 프로그램이 끝날 때까지 안 돌려준다 — 위의 다른 장치와 같은 방식
        && let Ok(host) = hal::place::place(hp, usbdirect::UsbDirect::new(sp, scr, tsc_hz))
    {
        let host: &'static mut usbdirect::UsbDirect = host;
        m.dev.set_usb_host(Some(host));
        attached = true;
        if loud {
            note(
                t,
                format_args!(
                    "Multimedia USB direct access + USB MP3: boot USB as one drive (time-limited synchronous requests, paths up to 64 bytes)\n"
                ),
            );
        }
    } else if let Some(fv) = fwv.as_deref_mut().map(|f| f as *mut fwvol::FwVols)
        && let Some(host) = fwvol::FwUsbHost::new(t, fv, tsc_hz)
    {
        // 넘겨받은 USB 없이 펌웨어 볼륨(SimpleFS·exFAT 폴백)을 읽는다. 펌웨어 호출은 메인 코어에서 막히므로 16 KiB 조각 + 64 KiB 미리 읽기로, 프레임 끝에 mmvid 가 부를 때만 읽는다.
        *fw_host_p = Some(host as *mut fwvol::FwUsbHost);
        m.dev.set_usb_host(Some(host));
        attached = true;
        if loud {
            note(
                t,
                format_args!(
                    "Multimedia USB direct access + USB MP3: firmware volumes (16 KiB reads, 64 KiB read-ahead, no reserved core needed)\n"
                ),
            );
        }
    } else if loud {
        say(
            t,
            format_args!("Multimedia USB direct access: no USB takeover or no memory - left out\n"),
        );
    }
    attached
}

/// 디지타이저: MSX 가 영상을 부르면(``SET VIDEO``·R#0 DG) 카메라를 켜고, 담는 중이면 가장 새 장을 VRAM 에 담는다 (프레임 돌리기 바로 앞).
/// 부름이 그치고 5 초 뒤에 끈다 — `COPY SCREEN` 을 잇달아 해도 카메라가 켰다 꺼졌다 하지 않게
fn video_in_step(vdp: &mut msx_core::vdp::Vdp<'_>, until: &mut u64, cur: &Settings, tsc_hz: u64) {
    let now = hal::time::tsc();
    if vdp.wants_video() && io_boot::camera::present() {
        *until = now + tsc_hz * 5;
        io_boot::camera::set_look(shell::camwin::look_of(
            cur.cam_mirror,
            cur.cam_bright,
            cur.cam_contrast,
        ));
    }
    io_boot::camera::want_msx(now < *until);
    if vdp.digitizing() && io_boot::camera::state() == io_boot::camera::State::On {
        io_boot::camera::read(|px| vdp.digitize(px, shell::camwin::SRC_W, shell::camwin::SRC_H));
    }
}

/// 설정 쓰기가 실패했을 때: 알림 띠(영구 실패는 처음 한 번만)와 다시 쓸 시각(영구 실패는 30 초, 아니면 2→4→8→10 초)
fn settings_failed(
    res: usbmenu::SaveRes,
    fail: &mut bool,
    gap: &mut u64,
    due: &mut u64,
    band_shown: &mut bool,
    now: u64,
    tsc_hz: u64,
) {
    let Some(f) = res.fail() else { return };
    let (g, band) = shell::wnote::retry_plan(f, *gap, tsc_hz, *band_shown);
    if band {
        res.report(shell::wnote::What::Settings, settings::PATH);
    }
    *band_shown = shell::wnote::is_permanent(f);
    *fail = true;
    *gap = g;
    *due = now + g;
}

/// 끝낼 때: IO 코어에 걸어 둔 뒤쪽 쓰기(상태·SRAM·설정)가 아직 남았는가
fn exit_writes_pending() -> bool {
    shell::doneroute::bg_busy() || shell::doneroute::sram_busy() || shell::doneroute::set_busy()
}

/// 어쩔 수 없이 기다리는 일(USB 쓰기 등): 그 순간만 기계가 멈추고(소리 링을 비움), 끝나면 시간을 보정 (옛 매크로 `blocking!`)
fn blocking<R>(
    snd_dev: &mut Option<SndDev<'_>>,
    pace: &mut Pace,
    perf: &mut Perf,
    body: impl FnOnce() -> R,
) -> R {
    let b0 = hal::time::tsc();
    if let Some(h) = snd_dev.as_mut() {
        shell::audio::silence_ring(h);
    }
    let r = body();
    bootlog::diag_waited(b0, "blocking"); // diag 전용 (제품판은 빈 함수)
    pace.target = hal::time::tsc();
    pace.paused += pace.target - b0;
    perf.resume(pace.target);
    r
}

/// MIDI 를 내보내는 단자 (MSX-MIDI, SFG = YM2148, Music Module = MC6850)
#[derive(Clone, Copy)]
enum Uart {
    MsxMidi,
    Sfg,
    Mm,
}

/// SFG(YM2148)·Music Module(MC6850) MIDI 단자: 같은 USB MIDI 장치로(단자마다 한 프레임 안 바이트를 이어서 보냄 — 받기는 MSX-MIDI 만).
/// 단자가 없거나(SFG UART 는 SFG 카트리지 안에 있어 없을 수 있음) 꺼져 있으면 아무 일 없음 (옛 매크로 `drain_uart!`). `usb` 는 `Option<Storage>`·`Option<&mut Storage>` 둘 다
fn drain_uart<S: core::borrow::BorrowMut<io_boot::Storage>>(
    audio: &mut shell::audio::Audio,
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    usb: &mut Option<S>,
    which: Uart,
) {
    let (present, src) = match which {
        Uart::MsxMidi => (true, msx_core::mididev::MDP_MSXMIDI), // 켜져 있는지는 부르는 쪽이 봄
        Uart::Sfg => (
            m.dev.sfg_midi_mut().is_some_and(|u| u.present),
            msx_core::mididev::MDP_SFG,
        ),
        Uart::Mm => (
            m.dev.mm_midi_mut().is_some_and(|u| u.present),
            msx_core::mididev::MDP_MM,
        ),
    };
    if !present {
        return;
    }
    let has = usb.as_ref().is_some_and(|u| u.borrow().has_midi());
    let mut mb = [(0u8, 0u32); 64];
    loop {
        let n = match which {
            Uart::MsxMidi => m.dev.io.midi.take(&mut mb),
            Uart::Sfg => m.dev.sfg_midi_mut().map_or(0, |u| u.take(&mut mb)),
            Uart::Mm => m.dev.mm_midi_mut().map_or(0, |u| u.take(&mut mb)),
        };
        audio.midi_sent += n as u64;
        if n > 0 {
            audio.midi_sent_at = hal::time::tsc().max(1);
            let mut raw = [0u8; 64];
            for (r, e) in raw.iter_mut().zip(&mb[..n]) {
                *r = e.0;
            }
            match usb.as_mut() {
                Some(u) if has && m.dev.ext.synth.midibus.is_none() => {
                    audio.midi_usb += u.borrow_mut().midi_send(&raw[..n]) as u64
                }
                _ => m.dev.midi_feed(&mb[..n], src), // 기계 틀: 꽂힌 기계들에게 (없으면 소프트웨어 음원)
            }
        }
        if n < mb.len() {
            break;
        }
    }
}

/// .mid 녹음기에 모인 것을 `Audio\MIDI_####.mid` 로 저장 (옛 매크로 `midi_rec_save!` — 저장 몸통 `save` 는 `blocking`·`with_sink` 로 부르는 쪽이 줌)
fn midi_rec_save(
    t: &BspToken,
    midi_smf: &mut Option<&'static mut [u8]>,
    audio: &mut shell::audio::Audio,
    toast: &mut Toast,
    save: impl FnOnce(&[u8], &mut [u8; 64]) -> (&'static str, Option<usize>),
) {
    if midi_smf.is_none() {
        *midi_smf = hal::uefi::alloc_pages(t, msx_core::mididev::SMF_BUF, false);
    }
    match midi_smf.as_deref_mut() {
        Some(buf) => {
            let n = audio.midi_out.take_smf(buf);
            if n > 0 {
                let mut nm = [0u8; 64];
                let r = save(&buf[..n], &mut nm);
                toast.saved(r, &nm);
            }
        }
        None => {
            audio.midi_out.flush_due = false;
            shell::wnote::post(shell::wnote::What::Audio, shell::wnote::Fail::Memory);
        }
    }
}

/// 창을 다시 그린 칸 `r` 에, 그 사이 MSX 화면에서 바뀐 칸(있으면)을 합쳐 한 번에 올릴 칸을 돌려준다(§8-25)
/// 두 사각형 (x0, y0, x1, y1) 이 겹치는 곳 (없으면 `None`)
fn rect_and(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> Option<(u32, u32, u32, u32)> {
    let q = (a.0.max(b.0), a.1.max(b.1), a.2.min(b.2), a.3.min(b.3));
    (q.0 < q.2 && q.1 < q.3).then_some(q)
}

/// 같은 크기(폭 `w`) 버퍼 사이에서 사각형 `q` (x0, y0, x1, y1) 를 줄째 복사
fn copy_rect(from: &[u32], to: &mut [u32], w: u32, q: (u32, u32, u32, u32)) {
    for y in q.1..q.3 {
        let (a, b) = ((y * w + q.0) as usize, (y * w + q.2) as usize);
        if let (Some(s), Some(d)) = (from.get(a..b), to.get_mut(a..b)) {
            d.copy_from_slice(s);
        }
    }
}

fn take_dirty(
    d: &mut Option<(u32, u32, u32, u32)>,
    r: (u32, u32, u32, u32),
) -> (u32, u32, u32, u32) {
    match d.take() {
        None => r,
        Some(o) => (o.0.min(r.0), o.1.min(r.1), o.2.max(r.2), o.3.max(r.3)),
    }
}

/// 화면 위 메뉴의 키 받기: PS/2 · 펌웨어 USB 키보드 · 넘겨받은 USB(입력 링). 새로 눌린 것만.
#[derive(Default)]
struct MenuKeys {
    ps2: overlay::Ps2Keys,
    prev_usb: [[u8; 8]; 8],
    prev_own: [u8; 8],
    raw_e0: bool,
    /// 창이 떠 있는 동안 단축키를 창보다 먼저 받는 거르개 (없으면 창이 키를 모두 — 메뉴 막대·확인 창)
    hot: Option<shell::keys::HotKeys>,
    /// 받은 단축키: 창을 닫고 할 일 (9.0.23 `key_event` 의 창 길: F10 = 모두 닫고 메뉴, 그 밖은 그 동작)
    hot_act: Option<Act>,
    /// 창을 둔 채 할 단축키 (음량·무음·화면 저장·녹음·녹화 — 9.0.23 도 창은 그대로)
    keep_act: Option<Act>,
    /// 마우스 오른쪽 단추 = Esc 한 번 (다음 키 읽기에 먼저 나감 — 마우스를 따로 받지 않는 창)
    esc: bool,
    /// 윈도우 키를 누르고 있음 · 윈도우+H 를 받음 · 지금 창의 화면 번호 (`shell::scrhelp`)
    win_down: bool,
    help: bool,
    topic: u8,
}

/// USB 보고 사이에서 새로 눌린 키 하나(수식 키 먼저) → 키 표 번호
fn usb_new_key(prev: &[u8; 8], r: &[u8; 8]) -> Option<u8> {
    let newmods = r[0] & !prev[0];
    if newmods != 0 {
        return Some(shell::keys::mod_key(newmods.trailing_zeros() as usize));
    }
    match shell::menu::new_press(prev, r) {
        0 => None,
        u => shell::keys::usage_key(u),
    }
}

/// [`usb_new_key`] 에서 수식 키는 빼고 새로 눌린 일반 키만 (단축키 편집기 — 수식 키는 단축키 거르개가 따라감)
fn usb_new_press(prev: &[u8; 8], r: &[u8; 8]) -> Option<u8> {
    match shell::menu::new_press(prev, r) {
        0 => None,
        u => shell::keys::usage_key(u),
    }
}

/// 이번에 온 PS/2 바이트들 (64 개까지)
fn ps2_bytes(t: &BspToken) -> ([u8; 64], usize) {
    let mut b = [0u8; 64];
    let mut n = 0;
    hal::uefi::ps2::poll(t, |x| {
        if n < b.len() {
            b[n] = x;
            n += 1;
        }
    });
    (b, n)
}

/// 이번에 온 펌웨어 USB 키보드 보고들 (키보드 번호, 보고) — 8 개까지
fn usb_reports(t: &BspToken) -> ([(usize, [u8; 8]); 8], usize) {
    let mut v = [(0usize, [0u8; 8]); 8];
    let mut n = 0;
    hal::uefi::usbkbd::poll(t, |i, r| {
        if n < v.len() {
            v[n] = (i & 7, *r);
            n += 1;
        }
    });
    (v, n)
}

impl MenuKeys {
    /// 창이 열려 있는 동안 단축키를 먼저 받게 한다 (`mode` = 받는 범위)
    fn arm(&mut self, sc: shell::shortcuts::Shortcuts, mode: shell::keys::HotMode) {
        match self.hot.as_mut() {
            Some(h) => h.mode = mode,
            None => self.hot = Some(shell::keys::HotKeys::new(sc, mode)),
        }
    }

    /// 단축키를 받는 범위만 바꿈 (거르개가 없으면 그대로)
    fn hot_mode(&mut self, mode: shell::keys::HotMode) {
        if let Some(h) = self.hot.as_mut() {
            h.mode = mode;
        }
    }

    /// 키 사건 하나를 단축키 거르개에 — `true` = 창에 주지 않음
    fn hot_key(&mut self, k: usize, p: bool) -> bool {
        if k == 0xDB || k == 0xDC {
            self.win_down = p;
        }
        if k == 0x23 && self.win_down {
            self.help |= p;
            return true;
        }
        let Some(h) = self.hot.as_mut() else {
            return false;
        };
        match h.ev(k, p) {
            shell::keys::Hot::Pass => false,
            shell::keys::Hot::Eat => true,
            shell::keys::Hot::Act(a) => {
                if matches!(a, Act::VolUp | Act::VolDown | Act::Mute)
                    || shell::keys::runs_in_place(a)
                {
                    self.keep_act = Some(a);
                } else if self.hot_act.is_none() {
                    self.hot_act = Some(a);
                }
                true
            }
        }
    }

    /// USB 보고 하나의 키 사건들을 거르개에 — 하나라도 단축키(또는 그 뗌)였으면 `true` (그 보고는 창에 주지 않음)
    fn hot_report(&mut self, prev: &[u8; 8], r: &[u8; 8]) -> bool {
        let mut ev = [(0usize, false); 16];
        let mut n = 0;
        shell::keys::usb_diff(prev, r, &mut |k: usize, p: bool| {
            if n < ev.len() {
                ev[n] = (k, p);
                n += 1;
            }
        });
        let mut hide = false;
        for &(k, p) in &ev[..n] {
            hide |= self.hot_key(k, p);
        }
        hide
    }

    /// 마지막 단축키를 아직 누르고 있나 (전면창 LAlt+↑↓ 길게 누름)
    fn hot_held(&self) -> bool {
        self.hot.as_ref().is_some_and(shell::keys::HotKeys::last_held)
    }

    /// 지금 눌려 있는 수식 키 (단축키 거르개가 따라간 것 — 없으면 0)
    fn hot_mods(&self) -> u8 {
        self.hot.as_ref().map_or(0, |h| h.mods())
    }

    /// 단축키 거르개의 표를 바꿈 (단축키 편집기가 표를 고쳤을 때)
    fn set_sc(&mut self, sc: shell::shortcuts::Shortcuts) {
        if let Some(h) = self.hot.as_mut() {
            h.set_table(sc);
        }
    }

    /// PC 키 하나를 날것으로(키 표 번호 = 세트 1, 확장 키는 + 0x80) — 키 편집기가 PC 키를 받을 때
    fn poll_raw(&mut self, t: &BspToken, usbio: Option<&mut io_boot::Storage>) -> Option<u8> {
        self.poll_raw_ex(t, usbio, false)
    }

    /// [`MenuKeys::poll_raw`] 와 같되 수식 키(Ctrl·Shift·Alt)의 눌림은 건너뛰고 그 뒤의 키를 준다 — 단축키 편집기가 "수식 키 + 키" 를 받을 때.
    /// 수식 키와 키가 한 프레임에 같이 와도 키를 잃지 않는다 (수식 키 상태는 단축키 거르개가 따라가며 [`MenuKeys::hot_mods`] 로 읽음)
    fn poll_chord(&mut self, t: &BspToken, usbio: Option<&mut io_boot::Storage>) -> Option<u8> {
        self.poll_raw_ex(t, usbio, true)
    }

    fn poll_raw_ex(
        &mut self,
        t: &BspToken,
        usbio: Option<&mut io_boot::Storage>,
        chord: bool,
    ) -> Option<u8> {
        if core::mem::take(&mut self.esc) {
            return Some(0x01); // 마우스 오른쪽 단추 = Esc
        }
        let mut got = None;
        let (bytes, nb) = ps2_bytes(t);
        for &b in &bytes[..nb] {
            if b == 0xE0 || b == 0xE1 {
                self.raw_e0 = true;
                continue;
            }
            let ext = core::mem::take(&mut self.raw_e0);
            let k = b & 0x7F | if ext { 0x80 } else { 0 };
            if self.hot_key(usize::from(k), b & 0x80 == 0) {
                continue;
            }
            if b & 0x80 == 0
                && got.is_none()
                && !(chord && shell::keys::mod_bit_of(usize::from(k)) != 0)
            {
                got = Some(k);
            }
        }
        let (reps, nr) = usb_reports(t);
        for &(i, r) in &reps[..nr] {
            let prev = self.prev_usb[i];
            if !self.hot_report(&prev, &r) && got.is_none() {
                got = if chord {
                    usb_new_press(&prev, &r)
                } else {
                    usb_new_key(&prev, &r)
                };
            }
            self.prev_usb[i] = r;
        }
        if let Some(st) = usbio {
            while let Some(r) = st.poll_key_report() {
                let prev = self.prev_own;
                if !self.hot_report(&prev, &r) && got.is_none() {
                    got = if chord {
                        usb_new_press(&prev, &r)
                    } else {
                        usb_new_key(&prev, &r)
                    };
                }
                self.prev_own = r;
            }
        }
        got
    }

    /// 메뉴 막대용: PC 키 사건(세트 1 번호 — 확장 키 + 0x80, 누름/뗌)을 차례대로. 단축키를 먼저 보려고 수식 키·뗌까지 날것으로 (대조 점검 37번)
    fn poll_ev(
        &mut self,
        t: &BspToken,
        usbio: Option<&mut io_boot::Storage>,
    ) -> ([(u8, bool); 16], usize) {
        let mut ev = [(0u8, false); 16];
        let mut n = 0;
        let mut all = [(0usize, false); 48];
        let mut na = 0;
        let mut push = |k: usize, p: bool| {
            if na < all.len() {
                all[na] = (k, p);
                na += 1;
            }
        };
        let (bytes, nb) = ps2_bytes(t);
        for &b in &bytes[..nb] {
            if b == 0xE0 || b == 0xE1 {
                self.raw_e0 = true;
                continue;
            }
            if matches!(b, 0x00 | 0xFF | 0xFA | 0xFE | 0xEE) {
                self.raw_e0 = false;
                continue;
            }
            let k = usize::from(b & 0x7F)
                | if core::mem::take(&mut self.raw_e0) {
                    0x80
                } else {
                    0
                };
            if k != 0xAA && k != 0xB6 {
                push(k, b & 0x80 == 0); // E0 2A·E0 36 = 가짜 Shift 는 버림 (9.0.23 process_keys)
            }
        }
        let (reps, nr) = usb_reports(t);
        for &(i, r) in &reps[..nr] {
            shell::keys::usb_diff(&self.prev_usb[i], &r, &mut push);
            self.prev_usb[i] = r;
        }
        if let Some(st) = usbio {
            while let Some(r) = st.poll_key_report() {
                shell::keys::usb_diff(&self.prev_own, &r, &mut push);
                self.prev_own = r;
            }
        }
        for &(k, p) in &all[..na] {
            if !self.hot_key(k, p) && n < ev.len() {
                ev[n] = (k as u8, p);
                n += 1;
            }
        }
        (ev, n)
    }

    fn poll(
        &mut self,
        t: &BspToken,
        usbio: Option<&mut io_boot::Storage>,
    ) -> ([Option<overlay::Key>; 8], usize) {
        let mut keys = [None; 8];
        let mut nk = 0;
        if core::mem::take(&mut self.esc) {
            keys[0] = Some(overlay::Key::Esc); // 마우스 오른쪽 단추 = Esc
            nk = 1;
        }
        let mut push = |k: Option<overlay::Key>| {
            if let Some(k) = k
                && nk < keys.len()
            {
                keys[nk] = Some(k);
                nk += 1;
            }
        };
        let (bytes, nb) = ps2_bytes(t);
        for &b in &bytes[..nb] {
            if b == 0xE0 || b == 0xE1 {
                self.raw_e0 = true;
                push(self.ps2.push(b));
                continue;
            }
            let k = usize::from(b & 0x7F)
                | if core::mem::take(&mut self.raw_e0) {
                    0x80
                } else {
                    0
                };
            if self.hot_key(k, b & 0x80 == 0) {
                let _ = self.ps2.push(b | 0x80); // 창 쪽 해독기는 뗌으로 받아 E0 상태만 지운다
            } else {
                push(self.ps2.push(b));
            }
        }
        let (reps, nr) = usb_reports(t);
        for &(i, r) in &reps[..nr] {
            let prev = self.prev_usb[i];
            if !self.hot_report(&prev, &r) {
                push(overlay::Key::from_hid(shell::menu::new_press(&prev, &r)));
            }
            self.prev_usb[i] = r;
        }
        if let Some(st) = usbio {
            while let Some(r) = st.poll_key_report() {
                let prev = self.prev_own;
                if !self.hot_report(&prev, &r) {
                    push(overlay::Key::from_hid(shell::menu::new_press(&prev, &r)));
                }
                self.prev_own = r;
            }
        }
        (keys, nk)
    }
}

#[allow(unsafe_code)]
// UEFI 진입점: 펌웨어가 넘긴 날 포인터로 hal 을 한 번 초기화하고 새 스택으로 넘어감 (셸에 남는 진입점 unsafe)
#[unsafe(export_name = "efi_main")]
extern "efiapi" fn efi_main(image: *mut c_void, st: *mut SystemTable) -> hal::uefi::Status {
    // SAFETY: UEFI 진입점, 한 번.
    let t = unsafe { hal::uefi::init_with_image(st, image) };
    hal::uefi::watchdog_off(&t);
    hal::uefi::clear_screen(&t);
    titleboot::arm(); // 켜자마자 타이틀이 화면을 맡는다 — 이 뒤의 준비 글은 화면에 안 나오고 기록 파일에만 (마스터님 2026-12-27)
    bootlog::init(&t); // A묶음 D1~D5: 진행 화면·지난 부팅 흔적·멈춤 감시
    bootlog::diag_stage("start");
    bootlog::diag_stage_risky("title.start");
    titleboot::start(&t); // 방 그림 풀기 → 첫 그림 → 타이머. 못 올리면 예전처럼 글로 간다
    bootlog::diag_note(format_args!(
        "title: {}",
        if titleboot::quiet() { "on - the boot text goes to this file only" } else { "off (no memory or no picture) - boot text on the screen as before" }
    ));
    // TSC 보정 (S1d: PM 타이머 → CPUID 15h → Stall. 9.0.23 은 Stall 100 ms 만 — 비교용으로 그 값도 잼)
    let (tsc_hz, tsc_method) = hal::uefi::tsc_calibrate(&t);
    TSC_HZ.store(tsc_hz, core::sync::atomic::Ordering::Relaxed);
    bootlog::set_tsc_hz(tsc_hz);
    titleboot::set_tsc_hz(tsc_hz); // 이때부터 타이틀이 움직인다
    // CPU 기능 감지 → SIMD 커널 고르기 (한 번, 구조조정 P1 `msx-simd`). 고른 판은 시험판 기록에만
    let simd = msx_simd::init();
    let _ = simd;
    // 보정 근거·캐시 진단 (시험판 전용 부팅 기록)
    let _ = tsc_method;
    let Some(stack) = hal::uefi::alloc_pages(&t, STACK, false) else {
        titleboot::stop(&t); // 타이머를 남긴 채 펌웨어로 돌아가지 않게
        return 1;
    };
    let mut boot = Boot {
        t,
        tsc_hz,
    };
    // SAFETY: stack 은 방금 받은 우리 전용 메모리, run 은 돌아오는 함수, boot 는 호출 동안 살아 있음.
    unsafe { hal::cpu::call_on_stack(stack, run, (&mut boot as *mut Boot).cast()) };
    0
}

#[allow(unsafe_code)] // `call_on_stack` 이 넘기는 날 포인터 하나를 `Boot` 로 되돌림 (진입점 짝)
extern "efiapi" fn run(arg: *mut c_void) {
    // SAFETY: efi_main 이 넘긴 Boot (같은 코어, 호출 동안 유효).
    let boot = unsafe { &mut *arg.cast::<Boot>() };
    // 기종을 바꾸면 `main_loop` 이 앞 세션을 모두 정리하고 `true` 로 돌아온다 — 새 기종으로 다시 켠다 (9.0.23 `switch_machine`)
    let mut carry = Carry::default();
    while main_loop(&boot.t, boot.tsc_hz, &mut carry) {}
    titleboot::stop(&boot.t); // 첫 화면 전에 실패해 나왔으면 타이틀을 내린다 (보통은 이미 끝나 있어 아무것도 안 함)
    bootlog::exit_ok();
    let b = &boot;
    hal::uefi::power_off(&b.t); // 끝내기 = 전원 끄기 (9.0.23 `A_EXIT_NOW`). 돌아오면 끄지 못한 것
    say(&b.t, format_args!("done (power off or reset)\n"));
    loop {
        core::hint::spin_loop();
    }
}

#[inline(always)]
fn say(t: &BspToken, s: core::fmt::Arguments<'_>) {
    let _ = (t, s);
}

/// 잘 됐다는 콘솔 글: 시험판에서만 찍는다. 제품판 콘솔에는 실패 글([`say`])만 나온다
fn note(t: &BspToken, s: core::fmt::Arguments<'_>) {
    let _ = (t, s);
}

/// 부팅 볼륨 경로 만들기 (`/` → `\`)
struct PathBuf {
    b: [u8; io_svc::PATH_MAX + 32],
    n: usize,
}
impl PathBuf {
    fn new() -> Self {
        Self {
            b: [0; io_svc::PATH_MAX + 32],
            n: 0,
        }
    }
    fn push(&mut self, s: &str) -> &mut Self {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = if c == b'/' { b'\\' } else { c };
                self.n += 1;
            }
        }
        self
    }
    fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
}

/// 대소문자 무시 같음 (9.0.23 `ieq`)
fn ieq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn basename(p: &str) -> &str {
    p.rsplit(['/', '\\']).next().unwrap_or(p)
}

/// 파일 읽는 길(경로는 펌웨어 꼴 `\Machines\...`): 펌웨어 부팅 볼륨, 또는 넘겨받은 USB 의 서비스(`usbmenu::read_path`)
type Reader<'r> = &'r mut dyn FnMut(&str, &mut [u8]) -> Option<usize>;

/// 글을 새 메모리에 옮겨 'static 으로 (기종 이름 — 부팅 동안 몇 번만)
fn static_str(t: &BspToken, s: &str) -> Option<&'static str> {
    let b = hal::uefi::alloc_pages(t, s.len().max(1), false)?;
    b[..s.len()].copy_from_slice(s.as_bytes());
    core::str::from_utf8(&b[..s.len()]).ok()
}

/// 0 으로 채운 새 메모리를 정수(또는 그 배열) `T` 의 조각 `n` 개로 (끝까지 'static) — `hal::place::zeroed_slice`
/// 그림 자리: 기종을 바꿔 앱을 새로 만들어도 앞서 잡은 것을 다시 쓴다 (펌웨어에 돌려주지 않는 메모리라 새로 잡으면 쌓임)
static PIC_KEEP: [hal::uefi::Keep; 9] = [const { hal::uefi::Keep::new() }; 9];
static ROOM_KEEP: [hal::uefi::Keep; 5] = [const { hal::uefi::Keep::new() }; 5];

fn kept_slice<T: hal::place::Zeroable>(t: &BspToken, k: &hal::uefi::Keep, n: usize) -> Option<&'static mut [T]> {
    let b = hal::uefi::alloc_pages_fit(t, k, (n * core::mem::size_of::<T>()).max(1))?;
    hal::place::zeroed_slice(b, n)
}

fn zeroed_slice<T: hal::place::Zeroable>(t: &BspToken, n: usize) -> Option<&'static mut [T]> {
    let b = hal::uefi::alloc_pages(t, (n * core::mem::size_of::<T>()).max(1), false)?;
    hal::place::zeroed_slice(b, n)
}

/// 0 으로 채운 새 메모리를 `T` 의 조각 `n` 개로 — `T` 가 정수가 아닌 구조체(0 바이트가 유효한 것을 부르는 쪽이 보장)일 때만
#[allow(unsafe_code)] // hal 의 봉인 트레이트로 표시할 수 없는 바깥 크레이트 구조체(`MbStorage`)용
fn zeroed_slice_any<T>(t: &BspToken, n: usize) -> Option<&'static mut [T]> {
    let b = hal::uefi::alloc_pages(t, (n * core::mem::size_of::<T>()).max(1), false)?;
    // SAFETY: `alloc_pages` 는 4 KiB 정렬·0 으로 채운 새 영역을 주고 이 호출만 쓴다. `T` 는 호출 쪽이 0 바이트가 유효한 꼴로만 고른다. 정렬·크기는 아래에서 확인한다.
    let (pre, mid, _) = unsafe { b.align_to_mut::<T>() };
    if !pre.is_empty() || mid.len() < n {
        return None;
    }
    Some(&mut mid[..n])
}

/// 새 메모리에 `v` 의 사본 `n` 개를 깔아 조각으로 (끝까지 'static). 0 바이트가 유효하다고 보장 못 하는 타입(`Option` 을 품은 구조체 등)용
fn filled_slice<T: Copy>(t: &BspToken, n: usize, v: T) -> Option<&'static mut [T]> {
    let b = hal::uefi::alloc_pages(t, (n * core::mem::size_of::<T>()).max(1), false)?;
    hal::place::place_filled(b, n, v)
}

/// 값 하나를 새 메모리에 놓아 'static 으로 (큰 값이 한 번만 스택을 지나게)
fn boxed_static<T>(t: &BspToken, v: T) -> Option<&'static mut T> {
    let b = hal::uefi::alloc_pages(t, core::mem::size_of::<T>().max(1), false)?;
    hal::place::place(b, v).ok()
}

/// MP4 재생 엔진(영상 h264bsd(Baseline)·OpenH264(Main/High)·소리 ALAC/AAC-LC, AVI 는 MJPEG·MPEG-4 와 PCM·AC3): 큰 버퍼들을 따로 잡아 빌려 준다. 한 군데라도 못 잡으면 `None`(MP4 열기는 오류 5, IDENT 의 MP4 비트도 꺼짐)
fn make_mp4_engine(t: &BspToken) -> Option<&'static mut dyn msx_core::mmplay::Mp4Engine> {
    use msx_core::h264::macroblock_layer::MbStorage;
    use msx_core::mp4audio::{self, Audio, AudioBufs};
    use msx_core::mp4play::{Bufs, MAXS, MAXSMP, Player};
    use msx_core::oh264::types::{MbInfo, NalUnit, PicMb, Pps, Sps};
    use msx_core::oh264_dec::{AnyDec, AnyMem, OhMem, oh_sizes};
    /// 1920×1088 의 매크로블록 수
    const MBS: usize = 8160;
    /// 해독 그림 영역(1080p 4:2:0 한 장 3 MB × 참조 프레임 여러 장) — Baseline 과 Main/High 해독기가 번갈아 쓴다 (열 때마다 하나만 활성)
    const ARENA: usize = 56 << 20;
    let oz = oh_sizes();
    let bufs = Bufs {
        off: zeroed_slice::<u32>(t, MAXS)?,
        size: zeroed_slice::<u32>(t, MAXS)?,
        dts: zeroed_slice::<u32>(t, MAXS)?,
        key: zeroed_slice::<u8>(t, MAXS / 8 + 8)?,
        sbuf: zeroed_slice::<u8>(t, MAXSMP as usize)?,
        nal: zeroed_slice::<u8>(t, MAXSMP as usize + 4096)?,
        jpg: zeroed_slice::<u8>(t, msx_core::jpegdec::PLANES_BYTES)?,
    };
    let mbs = zeroed_slice_any::<MbStorage>(t, MBS)?;
    for e in mbs.iter_mut() {
        *e = MbStorage::zero();
    }
    let gm = zeroed_slice::<u32>(t, MBS)?;
    let arena = zeroed_slice::<u8>(t, ARENA)?;
    // Main/High(OpenH264) 전용 영역 (그림 영역은 위 arena 를 빌려 씀)
    let oh = OhMem {
        pic_mb: filled_slice(t, oz.pic_mb, PicMb::default())?,
        mbs: filled_slice(t, oz.mbs, MbInfo::default())?,
        coef: zeroed_slice::<i16>(t, oz.coef)?,
        dequant: zeroed_slice::<u16>(t, oz.dequant)?,
        spss: filled_slice(t, oz.spss, Sps::default())?,
        ppss: filled_slice(t, oz.ppss, Pps::default())?,
        nals: filled_slice(t, oz.nals, NalUnit::default())?,
        raw: zeroed_slice::<u8>(t, oz.raw)?,
    };
    let ybuf = zeroed_slice::<u8>(t, msx_core::mp4info::LIM_PICTURE_BYTES_MAX as usize)?;
    let conv = boxed_static(t, msx_core::mp4conv::Conv::new())?;
    let player = Player::new(
        bufs,
        AnyDec::new(AnyMem {
            bsd_mbs: mbs,
            bsd_group_map: gm,
            arena,
            oh,
            ybuf,
        })
        .with_mpeg4(filled_slice(t, 2 * MBS, msx_core::mpeg4::Mb::default())?, filled_slice(t, MBS, [[0i16; 15]; 6])?),
        conv,
    );
    let ab = AudioBufs {
        off: zeroed_slice::<u32>(t, MAXS)?,
        size: zeroed_slice::<u32>(t, MAXS)?,
        cum: zeroed_slice::<u32>(t, MAXS)?,
        buf: zeroed_slice::<u8>(t, mp4audio::MAXSMP)?,
        pcm: zeroed_slice::<i16>(t, mp4audio::MAXSMP)?,
        alac_out: zeroed_slice::<i16>(t, 32768)?,
    };
    let alac = boxed_static(t, msx_core::alac::Alac::new())?;
    let aac = boxed_static(t, msx_core::aac::AacLc::new())?;
    let au = Audio::new(ab, alac, aac).with_ac3(boxed_static(t, msx_core::ac3::Ac3::new())?);
    // 해독은 일꾼 코어에서 (일꾼이 없으면 엔진이 이 코어에서 그대로 풂): 읽어 둘 자리와 상태 칸
    let stage = zeroed_slice::<u8>(t, msx_core::mmplay::STAGE_BYTES)?;
    let state = boxed_static(t, core::sync::atomic::AtomicU8::new(0))?;
    let job = boxed_static(t, msx_core::mmplay::VideoJob::new(player, stage, state))?;
    // 화질: 겹쳐 그릴 큰 그림(일꾼용·화면용)과 보정 그림 자리. 메모리가 모자라면 그 기능만 없음
    let hi = msx_core::hipic::HI_PIXELS;
    let mut front = None;
    if let (Some(a), Some(b), Some(key)) = (
        zeroed_slice::<u32>(t, hi),
        zeroed_slice::<u32>(t, hi),
        zeroed_slice::<u8>(t, 256 * 212 * 2),
    ) {
        job.set_hi_buf(a);
        front = Some((b, key));
    }
    if let Some(e) = zeroed_slice::<u8>(t, msx_core::mp4info::LIM_PICTURE_BYTES_MAX as usize) {
        job.set_enhance_buf(e);
    }
    let eng = boxed_static(t, msx_core::mmplay::Mp4Play::new_bg(job, au))?;
    if let Some((pix, key)) = front {
        eng.set_front(pix, key);
    }
    if let Some(c) = zeroed_slice::<u8>(t, msx_core::mmplay::OPEN_BYTES) {
        eng.set_open_cache(c);
    }
    // 시험판: 해독 시간을 프레임 프로파일러(영상 해독 구간)로 — 제품판은 감싸지 않음
    Some(eng)
}

/// 부팅 USB 의 파일 하나를 새 메모리에 읽기 (끝까지 'static — 부팅 동안 한 번만). 무선랜 펌웨어·`DRV\ATH10K.INI` 용(제품판에도 있음)
fn read_drv(t: &BspToken, v: &BootVol, path: &str, max: usize) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, max, false)?;
    let n = v.read(t, path, buf).ok().filter(|&n| n > 0)?;
    Some(&mut buf[..n])
}

/// 기종 롬 SHA-1 기억(`shell::romsha`)이 쓰는 부팅 볼륨 길 (9.0.23 `rom_find_cb`·`rom_seen_cb`): 읽기는 `BootVolume`, 폴더 목록·쓰기는 펌웨어 파일 시스템(`sfs`)
struct BootSha<'a> {
    t: &'a BspToken,
    v: &'a BootVol,
    sfs: Option<hal::uefi::sfs::Vol>,
    /// 훑을 때 파일을 읽는 임시 메모리 (처음 훑을 때만 잡음)
    scratch: Option<&'static mut [u8]>,
}

impl<'a> BootSha<'a> {
    fn new(t: &'a BspToken, v: &'a BootVol) -> Self {
        let sfs = matches!(v, BootVol::Fw(_))
            .then(|| {
                hal::uefi::file::boot_device_handle(t).and_then(|h| hal::uefi::sfs::Vol::open(t, h))
            })
            .flatten();
        Self {
            t,
            v,
            sfs,
            scratch: None,
        }
    }
}

impl shell::romsha::ShaIo for BootSha<'_> {
    fn list(&mut self, dir: &str, f: &mut dyn FnMut(&str) -> bool) -> bool {
        match self.sfs.as_ref() {
            Some(sv) => sv.list(dir, |nm, is_dir, _, _| is_dir || f(nm)),
            None => self.v.list(dir, &mut |nm, is_dir| is_dir || f(nm)),
        }
    }
    fn read(&mut self, path: &str, buf: &mut [u8]) -> Option<usize> {
        self.v.read(self.t, path, buf).ok().filter(|&n| n > 0)
    }
    fn sha_of(&mut self, path: &str) -> Option<msx_core::romdb::Hex> {
        if self.scratch.is_none() {
            self.scratch = hal::uefi::alloc_pages(self.t, shell::romsha::SCAN_MAX, false);
        }
        let buf = self.scratch.as_deref_mut()?;
        let n = self.v.read(self.t, path, buf).ok()?;
        (shell::romsha::SCAN_MIN..=shell::romsha::SCAN_MAX)
            .contains(&n)
            .then(|| msx_core::romdb::sha1_hex(&buf[..n]))
    }
    fn write(&mut self, path: &str, data: &[u8]) -> bool {
        match self.sfs.as_ref() {
            Some(sv) => sv.write_file(path, data, true).is_ok(),
            None => self.v.write(path, data),
        }
    }
}

/// `load_machine` 에 주는 롬 SHA-1 기억 (기종 폴더에 없는 롬을 Shared Roms 에서 같은 SHA-1 로 찾고, 읽은 롬을 기억함)
struct ShaCtx<'a> {
    rs: &'a mut shell::romsha::RomSha,
    io: &'a mut dyn shell::romsha::ShaIo,
}

/// 기종 읽기 실패 이유
enum LoadError {
    MissingConfig,
    Parse(&'static str),
    Vdp(&'static str),
    Setup(msx_core::msx::SetupError<'static>),
    NoMemory,
}

impl core::fmt::Display for LoadError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::MissingConfig => f.write_str("missing config.ini"),
            Self::Parse(e) => f.write_str(e),
            Self::Vdp(v) => write!(f, "needs {v}: this video chip is not supported"),
            Self::Setup(e) => write!(f, "{e}"),
            Self::NoMemory => f.write_str("out of memory"),
        }
    }
}

/// 9.0.23 `machine_load`: `\Machines\<이름>\config.ini` → 롬은 config.ini 에 적힌 경로(볼륨 최상위 기준) → 기종 폴더 + 파일 이름.
/// 기본 기종(C-BIOS)은 못 읽은 파일을 내장본으로 (`emb_read`). `rd = None` = 내장본만.
/// `fw_turbor` = 설정 `FirmwareSwitch=1` — turbo R 펌웨어 롬(종류 27·68)을 붙임(9.0.23 `msx_fw_turbor`, 옛 전역 `FW_TURBOR`)
/// `rsha` = 기종 롬 SHA-1 기억 (9.0.23 `machine_rom_find`·`machine_rom_seen`, 대조 점검 59번 — 없으면 이름으로만 찾음)
fn load_machine(
    t: &BspToken,
    mut rd: Option<Reader<'_>>,
    name: &'static str,
    fw_turbor: bool,
    mut rsha: Option<ShaCtx<'_>>,
) -> Result<(Spec<'static>, bool), LoadError> {
    let fallback = ieq(name, FALLBACK_MACHINE);
    let mut p = PathBuf::new();
    p.push("\\Machines\\").push(name).push("\\config.ini");
    let cfg = rd.as_mut().and_then(|r| {
        let buf = hal::uefi::alloc_pages(t, CFG_MAX, false)?;
        let n = r(p.as_str(), buf).filter(|&n| n > 0)?;
        Some(&mut buf[..n])
    });
    let (text, from_file): (&'static str, bool) = match cfg {
        Some(b) => {
            // 9.0.23 은 바이트로 읽는다: UTF-8 이 아니면 ASCII 밖 글자를 ? 로
            if core::str::from_utf8(b).is_err() {
                b.iter_mut().filter(|c| **c >= 0x80).for_each(|c| *c = b'?');
            }
            (core::str::from_utf8(b).unwrap_or(""), true)
        }
        None if fallback => (CBIOS_CFG, false),
        None => return Err(LoadError::MissingConfig),
    };
    let mut prof = Profile::parse(text).map_err(|e| {
        // 오류 글은 오래 살아야 하므로 고정 글로
        LoadError::Parse(match e {
            msx_core::profile::ParseError::BadSlotLine(_) => "bad [Slots] line",
            msx_core::profile::ParseError::OutOfRange(_) => "slot/block out of range",
            msx_core::profile::ParseError::TooManyRegions => "too many regions",
            msx_core::profile::ParseError::RomWithoutFile(_) => "ROM region without file",
            msx_core::profile::ParseError::Overlap => "overlapping regions",
            msx_core::profile::ParseError::NoRegions => "no memory regions",
        })
    })?;
    prof.fw_turbor = fw_turbor; // turbo R 내장 소프트웨어 롬(27·68) — 설정 `FirmwareSwitch=1`
    if !msx_core::vdp::vdp_supported(prof.vdp) {
        return Err(LoadError::Vdp(prof.vdp));
    }
    let mut rest: &'static mut [u8] = match rd {
        Some(_) => hal::uefi::alloc_pages(t, ROM_POOL, false).ok_or(LoadError::NoMemory)?,
        None => &mut [],
    };
    let spec = Spec::new(prof, |r| {
        let base = basename(r.file);
        if let Some(rd) = rd.as_mut() {
            let mut p1 = PathBuf::new();
            p1.push("\\").push(r.file);
            let mut p2 = PathBuf::new();
            p2.push("\\Machines\\").push(name).push("\\").push(base);
            // 9.0.23 machine.c:97-99·122 — 펌웨어 영역(Fw)은 큰 펌웨어 롬 자리(machine_big, 4 MiB — FS-A1GT 4 MB 등)에 읽고 풀(used)에 더하지 않는다.
            // 9.0.23 은 시작 때 한 번 잡은 자리 하나를 모든 Fw 영역이 같이 쓰지만(장치 m->fw 가 하나), 여기서는 Fw 영역마다 따로 잡는다. 못 잡으면 9.0.23 처럼 풀에 읽는다.
            if r.kind == msx_core::profile::RegionType::Fw
                && let Some(big) = hal::uefi::alloc_pages(t, FW_BIG, false)
            {
                let n = [p1.as_str(), p2.as_str()]
                    .into_iter()
                    .find_map(|p| rd(p, &mut *big).filter(|&n| n > 0));
                // 9.0.23 machine.c:97-101: 이름으로 못 찾으면 기억해 둔 SHA-1 로 Shared Roms 에서, 읽은 롬은 기억
                let n = n.or_else(|| {
                    rsha.as_mut()
                        .and_then(|c| c.rs.find_file(&mut *c.io, base, &mut *big))
                        .filter(|&n| n > 0)
                });
                let big: &'static [u8] = big;
                if let (Some(n), Some(c)) = (n, rsha.as_mut()) {
                    c.rs.remember(&mut *c.io, base, &big[..n]);
                }
                return n.map(|n| &big[..n]);
            }
            for path in [p1.as_str(), p2.as_str()] {
                if let Some(n) = rd(path, rest)
                    && n > 0
                {
                    let (head, tail) = core::mem::take(&mut rest).split_at_mut(n);
                    rest = tail;
                    if let Some(c) = rsha.as_mut() {
                        c.rs.remember(&mut *c.io, base, head);
                    }
                    return Some(&*head);
                }
            }
            if let Some(n) = rsha
                .as_mut()
                .and_then(|c| c.rs.find_file(&mut *c.io, base, &mut *rest))
                .filter(|&n| n > 0)
            {
                let (head, tail) = core::mem::take(&mut rest).split_at_mut(n);
                rest = tail;
                return Some(&*head);
            }
        }
        if fallback && ieq(base, "cbios_main_msx1.rom") {
            Some(CBIOS_MAIN)
        } else if fallback && ieq(base, "cbios_logo_msx1.rom") {
            Some(CBIOS_LOGO)
        } else {
            None
        }
    })
    .map_err(LoadError::Setup)?;
    Ok((spec, from_file))
}

/// MoonSound 웨이브 롬 (9.0.23 machine.c:124-138): 기종 설정의 MoonSound 줄 파일(볼륨 최상위 기준, 비어 있으면 건너뜀) →
/// `Machines\Shared Roms\MOONSOUND.rom` → `yrw801.rom`. 1 MiB 이상이어야 받고 2 MiB 까지 쓴다. 못 찾으면 `spec` 의 빠진 롬에 `MOONSOUND.rom`.
/// (9.0.23 은 2 MiB 보다 큰 파일을 앞 2 MiB 만 읽어 받지만, 여기 읽기는 버퍼보다 큰 파일을 못 읽어 2 MiB 까지만 받음)
fn read_moon(t: &BspToken, rd: Reader<'_>, spec: &mut Spec<'_>) -> Option<&'static mut [u8]> {
    if !spec.prof.moonsound {
        return None;
    }
    let found = hal::uefi::alloc_pages(t, msx_core::opl4::RAM_SIZE, false).and_then(|buf| {
        let n = [spec.prof.ms_rom]
            .into_iter()
            .filter(|f| !f.is_empty())
            .map(|f| {
                let mut p = PathBuf::new();
                p.push("\\").push(f);
                p
            });
        let alt = extdev::MOON_ROMS.iter().map(|f| {
            let mut p = PathBuf::new();
            p.push(f);
            p
        });
        let n = n.chain(alt).find_map(|p| {
            rd(p.as_str(), &mut *buf).filter(|&n| n >= msx_core::opl4::RAM_SIZE / 2)
        })?;
        Some(&mut buf[..n.min(msx_core::opl4::RAM_SIZE)])
    });
    if found.is_none() && spec.n_missing < spec.missing.len() {
        spec.missing[spec.n_missing] = "MOONSOUND.rom";
        spec.n_missing += 1;
    }
    found
}

/// Makoto(YM2608) 리듬 롬 8 KiB (9.0.23: `Machines\Shared Roms\ym2608_adpcm_rom.bin` 또는 `.rom`, 배포하지 않음 — 없으면 리듬만 무음)
fn read_makoto_rom(t: &BspToken, rd: Reader<'_>) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, 8192, false)?;
    let n = [
        r"\Machines\Shared Roms\ym2608_adpcm_rom.bin",
        r"\Machines\Shared Roms\ym2608_adpcm_rom.rom",
    ]
    .into_iter()
    .find_map(|p| rd(p, &mut *buf).filter(|&n| n > 0))?;
    Some(&mut buf[..n.min(8192)])
}

/// Music Module(Philips NMS-1205) 롬 (9.0.23: `Shared Roms` 의 nms1205.rom · MusicModulePH12.ROM · MusicModulePH11.ROM, 배포하지 않음 — 없으면 빈 롬)
fn read_music_rom(t: &BspToken, rd: Reader<'_>) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, MUSIC_ROM_MAX, false)?;
    let n = [
        r"\Machines\Shared Roms\nms1205.rom",
        r"\Machines\Shared Roms\MusicModulePH12.ROM",
        r"\Machines\Shared Roms\MusicModulePH11.ROM",
    ]
    .into_iter()
    .find_map(|p| rd(p, &mut *buf).filter(|&n| n > 0))?;
    Some(&mut buf[..n.min(MUSIC_ROM_MAX)])
}

/// Gouda SCSI 롬 16 KiB (9.0.23 spcat id 45: `Shared Roms` 의 NOVAXIS.rom · novaxis.rom, 배포하지 않음 — 없으면 빈 16 KiB). 16 KiB 가 아니면 못 씀(9.0.23 도 거절)
fn read_gouda_rom(t: &BspToken, rd: Reader<'_>) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, SLOT_A_SPECIAL_ROM, false)?;
    let n = [
        r"\Machines\Shared Roms\NOVAXIS.rom",
        r"\Machines\Shared Roms\novaxis.rom",
    ]
    .into_iter()
    .find_map(|p| rd(p, &mut *buf).filter(|&n| n > 0))?;
    Some(&mut buf[..n.min(SLOT_A_SPECIAL_ROM)])
}

/// X86 Multimedia 카트리지 롬 16 KiB (9.0.23 `kernel/x86mm_rom.inc` 의 앞 263 바이트 + FFh — 4000h 에 보이는 작은 롬, 부팅 때 글자 "X86MM-ID" 를 찍음)
static MM_ROM: &[u8] = include_bytes!("../data/x86mm_rom.bin");

/// 네트워크 카트리지 롬 파일 (9.0.23 이 부팅 때 `Machines\Shared Roms\X86-Network.rom` 으로 써 두는 것 — 있고 16 KiB 이면 그것을, 없으면 내장본을 쓴다)
fn read_net_rom(t: &BspToken, rd: Reader<'_>) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, SLOT_A_SPECIAL_ROM, false)?;
    let n = rd(r"\Machines\Shared Roms\X86-Network.rom", &mut *buf)
        .filter(|&n| n == SLOT_A_SPECIAL_ROM)?;
    Some(&mut buf[..n])
}

/// X86 Multimedia 카트리지 롬 파일 (9.0.23 이 부팅 때 `Machines\Shared Roms\X86-Multimedia.rom` 으로 써 두는 것 — 있고 16 KiB 이면 그것을, 없으면 내장본을 쓴다. 시험 롬을 이 자리에 둬서 돌려 보기도 함)
fn read_mm_rom(t: &BspToken, rd: Reader<'_>) -> Option<&'static mut [u8]> {
    let buf = hal::uefi::alloc_pages(t, SLOT_A_SPECIAL_ROM, false)?;
    let n = rd(r"\Machines\Shared Roms\X86-Multimedia.rom", &mut *buf)
        .filter(|&n| n == SLOT_A_SPECIAL_ROM)?;
    Some(&mut buf[..n])
}

/// SCSI 특수 카트리지 번호 → (매퍼, 롬/SRAM 바이트) (9.0.23 spcat 45·50~57)
fn scsi_cart_spec(n: u8) -> Option<(Mapper, usize)> {
    match n {
        45 => Some((Mapper::Gouda, SLOT_A_SPECIAL_ROM)),
        50..=53 => Some((Mapper::MegaScsi, (128usize << (n - 50)) << 10)),
        54..=57 => Some((Mapper::WaveScsi, (128usize << (n - 54)) << 10)),
        _ => None,
    }
}

/// SoundFont 폴더 목록을 못 읽을 때(부팅 볼륨 없음) 찾아보는 이름 — 9.0.23 배포에 든 파일. 9.0.23 은 `SoundFont=` 가 없으면 폴더의 첫 .sf2 를 고름(`sf_load_slot`)
const DEFAULT_SF: &str = "TimGM6mb.sf2";

/// MIDI 롬·SoundFont 읽기(`shell::midiload`)에 UEFI 페이지를 대 준다 — 한 번 잡은 것은 끝까지 안 돌려준다 (Gm5 와 같은 방식)
struct MidiAlloc<'a>(&'a BspToken);

impl shell::midiload::Alloc for MidiAlloc<'_> {
    fn bytes(&mut self, n: usize) -> Option<&'static mut [u8]> {
        hal::uefi::alloc_pages(self.0, n, false)
    }

    /// 큰 `Synth`(약 1.4 MiB)를 새 자리에 만든다 — 값이 스택을 한 번 지나가므로 이 함수만 큰 틀을 쓰게 따로 둠 (스택 8 MiB)
    #[inline(never)]
    fn mt32(&mut self) -> Option<&'static mut msx_core::mt32::Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::mt32::Synth>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::mt32::Synth::new()).ok()
    }

    /// LA 실기 보드(약 2 MiB)를 새 자리에 만든다 — 값이 스택을 한 번 지나가므로 따로 둠
    #[inline(never)]
    fn la(&mut self) -> Option<&'static mut msx_core::la::unit::LaUnit> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::la::unit::LaUnit>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::la::unit::LaUnit::new()).ok()
    }

    /// CM-32P 보드(약 1.2 MiB)를 새 자리에 만든다 — `new` 가 `const` 라도 값이 스택을 한 번 지나가므로 이 함수만 큰 틀을 쓰게 따로 둠
    #[inline(never)]
    fn cm32p(&mut self) -> Option<&'static mut msx_core::cm32p::board::Cm32p> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::cm32p::board::Cm32p>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::cm32p::board::Cm32p::new()).ok()
    }

    /// SC-8820 엔진(약 1.4 MiB)을 새 자리에 만든다 — SC-8850 과 같은 길
    #[inline(never)]
    fn sc8820(&mut self) -> Option<&'static mut msx_core::sc8820::synth::Sc8820Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::sc8820::synth::Sc8820Synth>() + 4096,
            false,
        )?;
        let s = hal::place::place(mem, msx_core::sc8820::synth::Sc8820Synth::new()).ok()?;
        // 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 두 일꾼에 나눌 길 (일꾼이 남을 때만 실제로 나뉨 — 소리는 같음)
        s.set_par(Some(&XP_PAR));
        Some(s)
    }

    /// JV-1080 엔진을 새 자리에 만든다 — SC-8850 과 같은 길 (XP 하나라 나눌 길은 없음)
    #[inline(never)]
    fn jv1080(&mut self) -> Option<&'static mut msx_core::jv1080::synth::Jv1080Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::jv1080::synth::Jv1080Synth>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::jv1080::synth::Jv1080Synth::new()).ok()
    }

    /// XV-3080 엔진을 새 자리에 만든다 — SC-8850 과 같은 길 (XP 두 칩의 목소리 준비를 짝 도우미와 나눌 길을 끼움, 일꾼이 남을 때만 실제로 나뉨 — 소리는 같음)
    #[inline(never)]
    fn xv3080(&mut self) -> Option<&'static mut msx_core::xv3080::synth::Xv3080Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::xv3080::synth::Xv3080Synth>() + 4096,
            false,
        )?;
        let s = hal::place::place(mem, msx_core::xv3080::synth::Xv3080Synth::new()).ok()?;
        s.set_par(Some(&XP_PAR));
        Some(s)
    }

    /// XV-3080 을 일꾼에서 켜는 일 자리 (맡긴 동안 움직이지 않게 따로 잡음 — 작음)
    fn xv_boot(&mut self) -> Option<&'static mut shell::midiload::XvBoot> {
        let mem = hal::uefi::alloc_pages(self.0, core::mem::size_of::<shell::midiload::XvBoot>() + 4096, false)?;
        hal::place::place(mem, shell::midiload::XvBoot::new()).ok()
    }

    /// MT-32 롬을 일꾼에서 여는 일 자리 (작음)
    fn mt_open(&mut self) -> Option<&'static mut shell::midiload::MtOpen> {
        let mem = hal::uefi::alloc_pages(self.0, core::mem::size_of::<shell::midiload::MtOpen>() + 4096, false)?;
        hal::place::place(mem, shell::midiload::MtOpen::new()).ok()
    }
    /// SC-8850 · SC-8820 을 일꾼에서 켜는 일 자리 (작음)
    fn p50_boot(&mut self) -> Option<&'static mut shell::midiload::GsBoot<msx_core::sc8850::synth::Sc8850Synth>> {
        let mem = hal::uefi::alloc_pages(self.0, core::mem::size_of::<shell::midiload::GsBoot<msx_core::sc8850::synth::Sc8850Synth>>() + 4096, false)?;
        hal::place::place(mem, shell::midiload::GsBoot::new()).ok()
    }
    fn p20_boot(&mut self) -> Option<&'static mut shell::midiload::GsBoot<msx_core::sc8820::synth::Sc8820Synth>> {
        let mem = hal::uefi::alloc_pages(self.0, core::mem::size_of::<shell::midiload::GsBoot<msx_core::sc8820::synth::Sc8820Synth>>() + 4096, false)?;
        hal::place::place(mem, shell::midiload::GsBoot::new()).ok()
    }

    /// MV-30 엔진을 새 자리에 만든다 (가벼움 — 나눌 길 없음)
    #[inline(never)]
    fn mv30(&mut self) -> Option<&'static mut msx_core::mv30::synth::Mv30Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::mv30::synth::Mv30Synth>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::mv30::synth::Mv30Synth::new()).ok()
    }

    /// SC-8850 엔진(약 3 MiB)을 새 자리에 만든다 — 값이 스택을 한 번 지나가므로(최대 몇 장) 스택은 40 MiB (`STACK`)
    #[inline(never)]
    fn sc8850(&mut self) -> Option<&'static mut msx_core::sc8850::synth::Sc8850Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::sc8850::synth::Sc8850Synth>() + 4096,
            false,
        )?;
        let s = hal::place::place(mem, msx_core::sc8850::synth::Sc8850Synth::new()).ok()?;
        // XP 두 칩을 표본마다 두 일꾼에 나눌 길 (일꾼이 남을 때만 실제로 나뉨 — 아니면 혼자, 소리는 같음)
        s.set_par(Some(&XP_PAR));
        Some(s)
    }

    /// SC-88Pro 엔진(약 2 MiB)을 새 자리에 만든다 — SC-88 과 같은 길
    #[inline(never)]
    fn sc88pro(&mut self) -> Option<&'static mut msx_core::sc88::synth::Sc88ProSynth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::sc88::synth::Sc88ProSynth>() + 4096,
            false,
        )?;
        let s = hal::place::place(mem, msx_core::sc88::synth::Sc88ProSynth::new()).ok()?;
        // 앞 표본의 LSP 와 이번 표본의 XP 목소리 준비를 두 일꾼에 나눌 길 (SC-88Pro·SK-88Pro·SC-880·VE-GS Pro·XPGS … 같은 보드, 일꾼이 남을 때만 — 소리는 같음)
        s.set_par(Some(&XP_PAR));
        Some(s)
    }

    /// SC-88 엔진(약 2 MiB)을 새 자리에 만든다 — CM-32P 와 같은 길 (값이 스택을 한 번 지나가므로 이 함수만 큰 틀을 쓰게 따로 둠)
    #[inline(never)]
    fn sc88(&mut self) -> Option<&'static mut msx_core::sc88::synth::Sc88Synth> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::sc88::synth::Sc88Synth>() + 4096,
            false,
        )?;
        hal::place::place(mem, msx_core::sc88::synth::Sc88Synth::new()).ok()
    }

    #[allow(unsafe_code)] // 4.7 MiB `Sc55` 를 스택에 만들지 않으려고 0 으로 채운 페이지를 그대로 그 값으로 봄 (0 바이트가 유효한 바깥 크레이트 구조체)
    fn sc55(&mut self) -> Option<&'static mut msx_core::sc55::Sc55> {
        let mem = hal::uefi::alloc_pages(
            self.0,
            core::mem::size_of::<msx_core::sc55::Sc55>() + 4096,
            false,
        );
        let Some(mem) = mem else {
            say(
                self.0,
                format_args!("MIDI: cannot allocate the SC-55 memory\n"),
            );
            return None;
        };
        // SAFETY: alloc_pages 는 4 KiB 정렬·0 으로 채운 새 영역(크기 충분)을 준다 — 0 바이트는 `Sc55` 의 모든 필드에 유효한 값이고, 나머지 두 필드는 `init_zeroed` 가 맞춘다.
        // (`Sc55::new()` 를 값으로 넘기면 4.7 MiB 가 스택을 지나가므로 이 길로.) 끝까지 안 돌려준다.
        let e = unsafe { &mut *mem.as_mut_ptr().cast::<msx_core::sc55::Sc55>() };
        e.init_zeroed();
        Some(e)
    }
}

/// 펌웨어 볼륨 한 번 읽기(앞단: 부팅 때 USB 를 넘겨받기 전) → `midiload::Src` — 한 번에 파일 전체를 읽는다
struct FwSrc<'v>(&'v BootVol, &'v BspToken);

impl shell::midiload::Src for FwSrc<'_> {
    fn size(&mut self, path: &str) -> Option<usize> {
        self.0
            .size(self.1, path)
            .filter(|&s| s > 0)
            .map(|s| s as usize)
    }

    fn read(&mut self, path: &str, off: usize, dst: &mut [u8]) -> Option<usize> {
        if off != 0 {
            return None;
        }
        self.0.read(self.1, path, dst).ok().filter(|&n| n > 0)
    }
}

/// 부팅 USB 컨트롤러를 넘겨받는다. 안 되면(모르는 USB 장치가 같이 있음 등) 이유를 알리고 펌웨어 USB 로 계속한다.
/// USB 를 못 넘겨받았다는 글을 화면에 두는 시간 (µs)
const TAKEOVER_FAIL_SHOW_US: usize = 5_000_000;

/// 무선 카드가 둘 이상인 PC: 켜기가 끝난 뒤 어느 카드가 켜졌는지·맡은 드라이버를 적는다 (무선 창의 "사용 중" 알약)
fn wifi_card_started(cards: &mut shell::wificard::Cards) {
    use shell::wificard::Drv;
    if !cards.many() {
        return;
    }
    let on = io_boot::wifi_active();
    // 켜진 카드: USB 동글이 켜졌으면 그 카드, 고른 동글이 안 돼 PCIe 가 대신 켜졌으면 첫 PCIe 카드, 아니면 고른 카드
    let usb_on = io_boot::usb_wifi_result().st == io_boot::UsbWifiSt::Ready;
    let is_usb = |c: &shell::wificard::Cards, i: usize| c.get(i).is_some_and(|x| x.id.usb.is_some());
    let at = if usb_on {
        (0..cards.len()).find(|&i| is_usb(cards, i))
    } else if on && is_usb(cards, cards.boot) {
        (0..cards.len()).find(|&i| !is_usb(cards, i))
    } else {
        on.then_some(cards.boot)
    };
    cards.active = at;
    // 고른 동글이 안 켜졌으면 그 까닭 번호 (창의 진단 줄 `(code 70)`)
    let ur = io_boot::usb_wifi_result();
    if is_usb(cards, cards.boot) && ur.st == io_boot::UsbWifiSt::Failed {
        cards.boot_fail = ur.code;
    }
    let drv = match io_boot::wifi_block_used() {
        Some(i) => Drv::Block(drvboot::wifi_block_ver(i)),
        None => Drv::BuiltIn,
    };
    if let Some(a) = at
        && !usb_on
    {
        cards.set_drv(a, drv);
    }
    let shown = at.unwrap_or(cards.boot);
    let mut chip = shell::toolwin::Txt::<48>::new();
    cards.chip(shown, &mut chip);
    bootlog::diag_note(format_args!(
        "wifi.card switch end active=#{} {} started={} drv={}{}",
        shown,
        chip.as_str(),
        u8::from(on),
        match drv {
            _ if usb_on => "usb-block",
            Drv::Block(_) if on => "block",
            _ if on => "built-in",
            _ => "-",
        },
        if at.is_some_and(|a| a != cards.boot) { " (chosen card did not start - fallback in the same boot)" } else { "" }
    ));
}

fn try_usbio(
    t: &BspToken,
    tsc_hz: u64,
    net: Option<io_boot::NetSetup>,
) -> Option<io_boot::Storage> {
    let clk = io_boot::clock_from_hz(tsc_hz);
    io_boot::set_diag_sink(|stage, s| {
        if stage {
            bootlog::diag_stage(s)
        } else {
            bootlog::diag_note(format_args!("{s}"))
        }
    }); // xHCI 넘겨받기 단계 기록(실기 진단 — 시험판 전용, 제품판은 빈 함수)
    let started = match net {
        Some(n) => io_boot::Storage::start_boot_net(t, clk, n),
        None => io_boot::Storage::start_boot(t, clk),
    };
    drvboot::usb_sound_boot_done(); // USB 소리 블록: 부팅 열거 끝 (이 뒤 `plan` 은 표시·감시 타이머 없이)
    match started {
        Ok(st) => {
            if net.is_some() {
                note(
                    t,
                    format_args!(
                        "network: {}\n",
                        match st.net_cards() {
                            (true, true) => "wired LAN and Wi-Fi both started (IP stacks on the reserved core)",
                            (true, false) if st.net_is_pci() => "PCI LAN found and started (IP stack on the reserved core)",
                            (true, false) => "USB LAN found and started (IP stack on the reserved core)",
                            (false, true) => "Wi-Fi started, no usable USB/PCI LAN (IP stack on the reserved core)",
                            (false, false) => "no usable LAN or Wi-Fi - the card has no connection",
                        }
                    ),
                );
            }
            say(
                t,
                format_args!(
                    "usbio: boot USB taken over (reserved core {}, {}, keyboard {}, mouse {})\n",
                    st.cpu(),
                    if st.is_exfat() { "exFAT" } else { "FAT" },
                    st.has_keyboard(),
                    st.has_mouse()
                ),
            );
            bootlog::diag_note(format_args!(
                "usbio: taken over (core {}, {}, kbd {}, mouse {}) res=ok",
                st.cpu(),
                if st.is_exfat() { "exFAT" } else { "FAT" },
                st.has_keyboard(),
                st.has_mouse()
            ));
            Some(st)
        }
        Err(e) => {
            say(
                t,
                format_args!("usbio: not used: {e:?} (firmware USB continues)\n"),
            );
            // 컨트롤러는 펌웨어에 돌려줬다(io-boot 가 실패 경로마다 돌려줌). 진짜 고장(넘겨받기·마운트·코어 시작)은 경고, 그 밖(맞는 컨트롤러 없음 등)은 설명.
            if matches!(
                e,
                io_boot::StartError::TakeOver(_)
                    | io_boot::StartError::Mount(_)
                    | io_boot::StartError::CoreStart
            ) {
                // 곧 MSX 화면이 덮으므로 읽거나 사진 찍을 수 있게 잠깐 멈춘다 (기계는 아직 켜기 전) — 진짜 고장일 때만.
                // 저장장치가 없는 것(NoStorage 등)은 고장이 아니라 멈추지 않는다 (2026-12-18 1번 노트북: 매 부팅 5 초 멈춤)
                hal::uefi::stall(t, TAKEOVER_FAIL_SHOW_US);
                bootlog::diag_warn(format_args!(
                    "USB takeover failed ({e:?}) - controller returned, firmware USB continues"
                ));
            } else {
                bootlog::diag_note(format_args!(
                    "usbio: not used ({e:?}) - firmware USB continues"
                ));
            }
            None
        }
    }
}

/// 경로의 파일 이름 부분(뒤 40 바이트까지)을 `out` 에 — 메뉴의 "현재 디스크" 줄
fn base40(path: &[u8], out: &mut [u8; 40]) -> usize {
    let b = path
        .iter()
        .rposition(|&c| c == b'/' || c == 0x5C)
        .map_or(path, |i| &path[i + 1..]);
    let mut cut = b.len().saturating_sub(40);
    // UTF-8 글자 가운데서 자르면 이름 전체가 안 보이므로 다음 글자 첫머리까지 민다
    while cut < b.len() && b[cut] & 0xC0 == 0x80 {
        cut += 1;
    }
    let b = &b[cut..];
    out[..b.len()].copy_from_slice(b);
    b.len()
}

/// `s` 의 앞 40 바이트까지(UTF-8 글자 가운데서 자르지 않음) — 메뉴 "현재 …" 줄 글
fn head40(s: &str) -> ([u8; 40], usize) {
    let mut n = s.len().min(40);
    while n > 0 && !s.is_char_boundary(n) {
        n -= 1;
    }
    let mut o = [0u8; 40];
    o[..n].copy_from_slice(&s.as_bytes()[..n]);
    (o, n)
}

/// 메뉴 막대가 보는 지금 상태 (그릴 때마다 값을 복사해 만든다 — 기계를 빌려 두지 않으려고)
/// `App::save_cur` 가 읽고 쓰는 `App` 밖 지역 값 (메인 고리의 `save_env!` 가 부를 때마다 만듦).
struct SaveEnv<'s> {
    t: &'s BspToken,
    tsc_hz: u64,
    video: &'s shell::fx::Video,
    /// IDE 마스터·슬레이브 하드 이미지 경로
    hds: (&'s str, &'s str),
    name: &'s str,
    cmos_battery: bool,
    pers: &'s mut usbmenu::Persist,
    /// 설정 쓰기용 USB 쓰기 자리 (처음 쓸 때 잡음)
    set_scratch: &'s mut Option<&'static mut [u8]>,
    /// 마지막으로 쓴 단축키 글의 해시
    sc_file_last: &'s mut u32,
}

/// `App::mb_env` 가 읽는 `App` 밖 지역 값 (메인 고리의 `mb_in!` 이 부를 때마다 만듦).
struct MbIn<'x> {
    /// 드라이브 A·B 에 든 이미지의 경로 길이
    len: (usize, usize),
    /// IDE 마스터·슬레이브 하드 이미지 경로
    hard: &'x str,
    hd2: &'x str,
    ini: &'x Settings,
    /// 카세트 단자가 있는 기종인가
    tape_port: bool,
    /// 기종 이름 (메뉴 막대 왼쪽 배지 밑 글)
    name: &'x str,
    turbo_r: bool,
}

struct MbEnv {
    paused: bool,
    speed: u64,
    speed_max: bool,
    muted: bool,
    master: u8,
    slot_ok: [bool; 8],
    /// 슬롯마다 꽂힌 특수 카트리지 종류 (없으면 −1) — X86MSX 묶음 '한 종류는 한 슬롯에만'(9.0.23 `x86_cart_in_other_slot`) 이면 그 줄을 흐리게
    sp_kinds: [i16; msx::CART_SLOTS],
    /// 네트워크 메뉴에 낼 줄 (유선 X86Ethernet 59 · 무선 x86wifi 68 카트리지가 꽂혀 있을 때). 유선은 랜카드도 있어야 함
    net_wired: bool,
    net_wifi: bool,
    cart: [Option<&'static str>; 8],
    /// 슬롯마다 "현재 롬" 줄 글 (9.0.23 `cart_name`: 넣은 롬 파일 이름·특수 카트리지 이름, 없으면 빈 칸 → "없음" — 대조 점검 46번)
    cart_name: [([u8; 40], usize); 8],
    /// 카트리지 자리마다 (기본 슬롯, 확장 슬롯)·기본 슬롯이 나뉘었나 — 미디어 메뉴의 슬롯 이름·차례 (9.0.23 `mdp_slot_name`·`cart_slot_order`, 대조 점검 48번)
    cart_at: [Option<(usize, usize)>; 8],
    subslotted: [bool; 4],
    /// 디스크 드라이브 수 (9.0.23 `disk_drives`: 가상 하드 카트리지면 2, 아니면 기종의 FDC 대수 — 대조 점검 49번)
    drives: u8,
    disk: [([u8; 40], usize); 2],
    /// "현재 테이프" 줄 글 (9.0.23 `A_INFO_TAPE`: 이름 (위치 / 크기)), "현재 하드" 줄 글 (마스터) — 대조 점검 47번
    tape_info: ([u8; 40], usize),
    hard_name: ([u8; 40], usize),
    hard2_name: ([u8; 40], usize),
    /// 테이프 안 파일 목록·개수·지금 읽기 자리 (9.0.23 `tape_scan` — 테이프 위치 ▶ 의 줄)
    tape_files: [msx_core::tape::TapeFile; msx_core::tape::TAPE_FILES_MAX],
    tape_n: usize,
    tape_at: usize,
    /// 가상 하드 C~H 줄 글 "C:  폴더" ("(연결 안 됨)") — 9.0.23 `item_text` 3.7.2
    vhd_text: [([u8; 40], usize); 6],
    /// 인쇄 미리보기 팝업 방식 (`PrnPreview` 0~2)
    prn_preview: u8,
    /// 프린터 방식 (`PrnMode` 0 끔 · 1 글 · 2 원본)
    prn_mode: u8,
    /// 프런트 스위치 (`FirmwareSwitch`)
    front_sw: bool,
    /// 가상 하드 C~H 에 폴더가 연결돼 있나
    vhd_set: [bool; 6],
    /// MIDI 단자가 있나 (9.0.23 `midi_cart_present`: GT 내장 MSX-MIDI 단자·MSX-MIDI·SFG·뮤직 모듈) — 없으면 MIDI 줄을 숨김
    midi: bool,
    reset_cart: bool,
    reset_disk: bool,
    reset_hd: bool,
    reset_hd_eject: bool,
    reset_vhd: bool,
    vhd_any: bool,
    sc: shell::shortcuts::Shortcuts,
    rec_audio: bool,
    rec_video: bool,
    /// 드라이브 A·B 쓰기 보호, 카세트 있음, 카세트 단자 있음, IDE 하드 있음 (3차 B2 매체 동작)
    wp: [bool; 2],
    tape: bool,
    tape_port: bool,
    hd: bool,
    hd2: bool,
    /// 최근 파일 (메뉴 "최근 파일 >" 의 줄 글 — 3차 A)
    recent: shell::recent::Recent,
    /// 롬 파일이 USB 에 없는 특수 카트리지 종류 (비트 k = 종류 k, 9.0.23 `sp_has_rom` 이 0) — 그 줄을 흐리게 하고 고르면 이유를 알림
    sp_missing: u128,
    /// 기종 배지(메뉴 막대 왼쪽): 세대와 짧은 이름
    era: usize,
    mach: ([u8; 40], usize),
    /// 레일 상태판 (2026-12-06): 디스크 A·B·테이프가 지금 읽고 쓰는 중, 음원마다 (있고 안 껐으면) 이번 프레임 소리 크기
    disk_busy: [bool; 2],
    tape_busy: bool,
    hd_busy: bool,
    snd_lvl: [Option<u16>; Ch::N],
}

/// 기종 세대 (9.0.23 `machine_gen`): 0 MSX, 1 MSX2, 2 MSX2+, 3 turbo R — 이름이 MSX 로 시작하면 첫 낱말, 아니면 칩으로
fn mach_gen(name: &str, turbo_r: bool, v9958: bool, v9938: bool) -> usize {
    let b = name.as_bytes();
    if b.len() >= 3 && b[..3].eq_ignore_ascii_case(b"msx") {
        let w = name.split(' ').next().unwrap_or("");
        return if w.eq_ignore_ascii_case("msxturbor") || w.eq_ignore_ascii_case("msxtr") {
            3
        } else if w.eq_ignore_ascii_case("msx2+") {
            2
        } else {
            usize::from(w.eq_ignore_ascii_case("msx2"))
        };
    }
    let lower = |p: &str| {
        b.windows(p.len())
            .any(|w| w.eq_ignore_ascii_case(p.as_bytes()))
    };
    if turbo_r || lower("turbor") || lower("turbo r") {
        3
    } else if v9958 {
        2
    } else {
        usize::from(v9938)
    }
}

impl MbEnv {
    fn sp_missing(&self, a: Act) -> bool {
        matches!(a, Act::SpecialKind(_, k) if k < 128 && self.sp_missing >> k & 1 != 0)
    }
}

impl shell::menubar::Env for MbEnv {
    /// 레일 상태판 (2026-12-06 시안): 슬롯 1·2(그 밖 슬롯은 꽂혔을 때) · 디스크(드라이브 수만큼) · 테이프(단자가 있으면) · 하드 · 음원
    fn rail_row(
        &self,
        i: usize,
        title: &mut [u8; 40],
        sub: &mut [u8; 40],
    ) -> Option<shell::menubar::RailRow> {
        use shell::menubar::{RailIcon, RailRow};
        fn put(b: &mut [u8; 40], s: &str) -> usize {
            let h = head40(s);
            *b = h.0;
            h.1
        }
        fn txt(v: &([u8; 40], usize)) -> &str {
            core::str::from_utf8(&v.0[..v.1]).unwrap_or("")
        }
        let mut k = 0usize;
        let empty = tr(S::RlEmpty);
        for n in 0..8 {
            if self.slot_ok[n] && (n < 2 || self.cart[n].is_some()) {
                if k == i {
                    // 슬롯 창·미디어 메뉴와 같은 이름 (실제 슬롯 번호 — 9.0.23 `mdp_slot_name`)
                    let at = self.cart_at[n];
                    let tn = match at {
                        Some((ps, _)) => shell::menubar::slot_label(
                            at,
                            self.subslotted[ps & 3],
                            shell::lang::get(),
                            title,
                        ),
                        None => {
                            let mut w = Cursor { b: title, n: 0 };
                            let _ = write!(w, "{} {}", tr(S::RlSlot), n + 1);
                            w.n
                        }
                    };
                    let on = self.cart[n].is_some();
                    let sn = put(sub, if on { txt(&self.cart_name[n]) } else { empty });
                    return Some(RailRow {
                        icon: RailIcon::Cart,
                        tn,
                        sn,
                        state: u8::from(on),
                        lvl: 0,
                    });
                }
                k += 1;
            }
        }
        for d in 0..usize::from(self.drives.min(2)) {
            if k == i {
                let mut w = Cursor { b: title, n: 0 };
                let _ = write!(w, "{} {}", tr(S::RlDisk), if d == 0 { 'A' } else { 'B' });
                let tn = w.n;
                let on = self.disk[d].1 > 0;
                let sn = put(sub, if on { txt(&self.disk[d]) } else { empty });
                return Some(RailRow {
                    icon: RailIcon::Disk,
                    tn,
                    sn,
                    state: if on && self.disk_busy[d] {
                        2
                    } else {
                        u8::from(on)
                    },
                    lvl: 0,
                });
            }
            k += 1;
        }
        if self.tape_port {
            if k == i {
                let tn = put(title, tr(S::RlTape));
                let sn = put(
                    sub,
                    if self.tape {
                        txt(&self.tape_info)
                    } else {
                        empty
                    },
                );
                return Some(RailRow {
                    icon: RailIcon::Tape,
                    tn,
                    sn,
                    state: if self.tape_busy {
                        2
                    } else {
                        u8::from(self.tape)
                    },
                    lvl: 0,
                });
            }
            k += 1;
        }
        if k == i {
            let tn = put(title, tr(S::RlHard));
            let sn = put(
                sub,
                if self.hd {
                    txt(&self.hard_name)
                } else if self.vhd_any {
                    tr(S::RlVhd)
                } else {
                    empty
                },
            );
            return Some(RailRow {
                icon: RailIcon::Hard,
                tn,
                sn,
                state: if self.hd && self.hd_busy {
                    2
                } else {
                    u8::from(self.hd || self.vhd_any)
                },
                lvl: 0,
            });
        }
        k += 1;
        // 소리는 세 줄만 (2026-12-06 마스터님): PSG · MIDI(MIDI 단자) · SOUND(그 밖의 모든 음원). 줄마다 가장 큰 소리, 그 묶음에 음원이 없으면 흐림
        let group = |c: Ch| match c {
            Ch::Psg => 0,
            Ch::Midi => 1,
            _ => 2,
        };
        let g = i.checked_sub(k)?;
        if g > 2 {
            return None;
        }
        let mut best: Option<u16> = None;
        for (n, l) in self.snd_lvl.iter().enumerate() {
            if let Some(l) = *l
                && group(Ch::ALL[n]) == g
            {
                best = Some(best.map_or(l, |b| b.max(l)));
            }
        }
        let tn = put(title, ["PSG", "MIDI", tr(S::RlSndAll)][g]);
        let lvl = best.map_or(0, |l| {
            ((shell::mixwin::meter_db(u32::from(l)) * 6 + 999) / 1000).clamp(0, 6) as u8
        });
        Some(RailRow {
            icon: RailIcon::Sound,
            tn,
            sn: 0,
            state: u8::from(best.is_some()),
            lvl,
        })
    }
    fn bar_machine(&self, name: &mut [u8; 40]) -> Option<(usize, usize)> {
        name[..self.mach.1].copy_from_slice(&self.mach.0[..self.mach.1]);
        Some((self.era, self.mach.1))
    }
    fn enabled(&self, a: Act) -> bool {
        match a {
            Act::Recent(k, i) => {
                self.recent
                    .get(shell::recent::kind_of_menu(k), usize::from(i))
                    .is_some()
                    && !((4..6).contains(&k) && self.drives < k - 3)
            }
            Act::TapeEject | Act::TapeRewind => self.tape,
            Act::TapeInsert | Act::TapeNew | Act::TapeWin => self.tape_port,
            Act::TapePos(i) => usize::from(i) < self.tape_n,
            // 9.0.23 action_state: 가상 하드가 잡혀 있으면 이미지 삽입·꺼내기를 막고, 하드 이미지가 있으면 빈 가상 하드 칸을 막음
            Act::HdInsert(0) => !self.vhd_any,
            Act::HdEject(0) => self.hd && !self.vhd_any,
            Act::Vhd(i) => !(self.hd || self.hd2) || self.vhd_set[usize::from(i) % 6],
            Act::PrnEnd => self.prn_mode != 0,
            Act::EjectAll => {
                self.tape
                    || self.cart.iter().any(Option::is_some)
                    || (self.drives > 0 && self.disk.iter().any(|d| d.1 > 0))
                    || (!self.vhd_any && (self.hd || self.hd2))
            }
            // 9.0.23 action_state: A_HD2_INSERT = 마스터가 있고 가상 하드 폴더가 없을 때, A_HD2_EJECT = 슬레이브가 있을 때
            Act::HdInsert(1) => self.hd && !self.vhd_any,
            Act::HdEject(1) => self.hd2,
            // 9.0.23 action_state: 롬이 없으면(sp_has_rom) 흐리게, 다른 슬롯에 같은 X86MSX 묶음 카트리지가 있으면 흐리게
            Act::SpecialKind(n, k) => {
                self.slot_ok[usize::from(n) & 7]
                    && !self.sp_missing(a)
                    && !shell::cartctl::x86_in_other_slot(
                        &self.sp_kinds,
                        usize::from(n),
                        i32::from(k),
                    )
            }
            Act::CartInsert(n) => self.slot_ok[usize::from(n) & 7],
            Act::CartEject(n) | Act::DbRegister(n) => self.cart[usize::from(n) & 7].is_some(),
            Act::Disks | Act::DiskInsert(_) | Act::DiskDir(_) | Act::DiskWp(_) => self.drives > 0,
            Act::DiskEject(n) | Act::DiskNext(n) => {
                self.drives > 0 && self.disk[usize::from(n) & 1].1 > 0
            }
            _ => true,
        }
    }
    fn menu_enabled(&self, m: shell::menubar::Menu) -> bool {
        use shell::menubar::Menu;
        match m {
            Menu::Cart(n) | Menu::Special(n, _) => self.slot_ok[usize::from(n) & 7],
            // 9.0.23 item_state: S_DISK_A = disk_drives() >= 1, S_DISK_B = >= 2, S_CASSETTE = tape_slot(), 최근 파일 ▶ = 목록이 비면 흐림
            Menu::Disk(d) => self.drives > d,
            Menu::Tape => self.tape_port,
            Menu::TapePos => self.tape_n > 0, // 9.0.23 item_state S_TAPE_POSG: 파일이 없으면 흐림
            Menu::HardIns | Menu::HardEj => !self.vhd_any, // 9.0.23 3.8.5·3.9.5: 가상 하드가 잡혀 있으면 삽입·꺼내기 ▶ 가 흐리고 안 열림
            Menu::Recent(k) => self.recent.count(shell::recent::kind_of_menu(k)) > 0,
            _ => true,
        }
    }
    fn hidden(&self, it: shell::menubar::Item) -> bool {
        use shell::menubar::{Item, Menu};
        match it {
            // 9.0.23 item_state −1: 이 기종·확장에 없는 카트리지 칸 3~8, MIDI 단자가 없을 때의 MIDI 창·MIDI 믹서, 빈 최근 파일 줄 (recent_max 8)
            Item::Sub(_, Menu::Cart(n)) => n >= 2 && !self.slot_ok[usize::from(n) & 7],
            Item::Act(_, Act::PropsMidi | Act::MidiMix) | Item::Sub(_, Menu::Midi) => !self.midi, // 옵션 > MIDI ▶ 줄도 단자가 없으면 숨김
            Item::Act(_, Act::MidiFront) => !self.midi, // 꽂힌 기기가 없어도 보인다 (전면창에서 음원을 고름 — 2026-12-28)
            Item::Act(_, Act::TapePos(i)) => usize::from(i) >= self.tape_n, // 9.0.23 item_state −1: 파일 수 넘는 줄은 숨김
            // 옵션 > 네트워크: 유선은 X86Ethernet(59), 무선은 x86wifi(68) 카트리지가 어느 슬롯에든 꽂혀 있을 때만 보이고 열린다 (마스터님 결정 2026-12-07). 둘 다 없으면 네트워크 ▶ 줄도 숨김
            Item::Sub(_, Menu::Network) => !(self.net_wired || self.net_wifi),
            Item::Act(_, Act::NetWifi) => !self.net_wifi,
            Item::Act(_, Act::NetWired) => !self.net_wired,
            Item::Act(_, Act::Recent(k, i)) => self
                .recent
                .get(shell::recent::kind_of_menu(k), usize::from(i))
                .is_none(),
            _ => false,
        }
    }
    fn sub_text(&self, m: shell::menubar::Menu, out: &mut [u8; 40]) -> usize {
        match m {
            shell::menubar::Menu::Cart(n) => {
                let at = self.cart_at[usize::from(n) & 7];
                let sub = at.is_some_and(|(ps, _)| self.subslotted[ps & 3]);
                shell::menubar::slot_label(at, sub, shell::lang::get(), out)
            }
            // 9.0.23 item_text 3.6.0: ▶ 옆에 지금 값 ("속도 · 100%")
            shell::menubar::Menu::Speed => {
                let mut w = Cursor { b: out, n: 0 };
                let _ = if self.speed_max {
                    write!(w, "{} \u{b7} {}", tr(S::MbOvSpeed), tr(S::MbOvXmax))
                } else {
                    write!(w, "{} \u{b7} {}%", tr(S::MbOvSpeed), self.speed)
                };
                w.n
            }
            _ => 0,
        }
    }
    fn cart_order(&self) -> [u8; 8] {
        shell::menubar::cart_slot_order(&self.cart_at)
    }
    fn missing(&self, a: Act) -> bool {
        self.sp_missing(a)
    }
    fn checked(&self, a: Act) -> bool {
        match a {
            Act::RunPause => self.paused,
            Act::SpeedMax => self.speed_max,
            Act::SpeedNormal => self.speed == 100 && !self.speed_max,
            Act::Speed2x => self.speed == 200 && !self.speed_max,
            Act::Speed4x => self.speed == 400 && !self.speed_max,
            Act::Mute => self.muted,
            Act::ResetAfterInsert => self.reset_cart,
            Act::DiskResetAfter => self.reset_disk,
            Act::HdResetInsert => self.reset_hd,
            Act::HdResetEject => self.reset_hd_eject,
            Act::VhdResetInsert => self.reset_vhd,
            Act::AudioRec => self.rec_audio,
            Act::VidRec => self.rec_video,
            Act::DiskWp(n) => self.wp[usize::from(n) & 1],
            Act::PrnPop(i) => self.prn_preview == i,
            Act::PrnOff => self.prn_mode == 0,
            Act::PrnText => self.prn_mode == 1,
            Act::PrnRaw => self.prn_mode == 2,
            Act::PanaFront => self.front_sw,
            _ => false,
        }
    }
    fn info(&self, i: shell::menubar::Info, out: &mut [u8; 40]) -> usize {
        use shell::menubar::Info;
        let mut w = Cursor { b: out, n: 0 };
        // 9.0.23 item_text: 값이 없으면 S_NONE, 음량은 무음이면 S_MUTED (대조 점검 44·46·47번)
        fn txt(v: &([u8; 40], usize)) -> &str {
            core::str::from_utf8(&v.0[..v.1]).unwrap_or("")
        }
        let none = tr(S::PrNone);
        let _ = match i {
            Info::Cart(n) => w.write_str(
                Some(txt(&self.cart_name[usize::from(n) & 7]))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(none),
            ),
            Info::Disk(n) => w.write_str(
                Some(txt(&self.disk[usize::from(n) & 1]))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(none),
            ),
            Info::Volume if self.muted => w.write_str(tr(S::MbMutedInfo)),
            Info::Volume => write!(w, "{}%", self.master),
            Info::Tape => w.write_str(
                Some(txt(&self.tape_info))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(none),
            ),
            Info::Hard(0) => w.write_str(
                Some(txt(&self.hard_name))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(none),
            ),
            Info::Hard(_) => w.write_str(
                Some(txt(&self.hard2_name))
                    .filter(|s| !s.is_empty())
                    .unwrap_or(none),
            ), // 9.0.23 `hd2_secs && hd2_name[0] ? hd2_name : S_NONE`
            Info::Blank => Ok(()),
        };
        w.n
    }
    fn key(&self, a: Act) -> Option<(u8, u8)> {
        self.sc.key_of(a)
    }
    fn act_text(&self, a: Act, out: &mut [u8; 40]) -> usize {
        match a {
            // 9.0.23 item_text 3.2.1: 지금 읽기 자리가 든 파일 앞에 "> ", 아니면 빈 3칸, 이름, 종류
            Act::TapePos(i) => {
                let i = usize::from(i);
                let Some(f) = self.tape_files[..self.tape_n].get(i) else {
                    return 0;
                };
                let next = self.tape_files[..self.tape_n]
                    .get(i + 1)
                    .map(|x| x.pos as usize);
                let here = self.tape_at >= f.pos as usize && next.is_none_or(|n| self.tape_at < n);
                let mut w = Cursor { b: out, n: 0 };
                let _ = write!(
                    w,
                    "{}{}",
                    if here { "> " } else { "   " },
                    core::str::from_utf8(&f.name).unwrap_or("?")
                );
                let _ = w.write_str(match f.kind {
                    0xD3 => "  (BASIC)",
                    0xEA => "  (ASCII)",
                    0xD0 => "  (BIN)",
                    _ => "  (DATA)",
                });
                return w.n;
            }
            // 9.0.23 item_text 3.7.2: "C:  폴더" (연결이 없으면 S_VHD_NONE)
            Act::Vhd(i) => {
                let (b, n) = self.vhd_text[usize::from(i) % 6];
                out[..n].copy_from_slice(&b[..n]);
                return n;
            }
            _ => {}
        }
        let Act::Recent(k, i) = a else { return 0 };
        let Some((_, name)) = self
            .recent
            .get(shell::recent::kind_of_menu(k), usize::from(i))
        else {
            return 0;
        };
        let mut w = Cursor { b: out, n: 0 };
        let _ = write!(w, "{}", name);
        w.n
    }
}
/// 부팅 첫 단계가 돌려주는 묶음 — 설정 파일(INI)·단축키 글·기종별 기록을 읽은 결과 (`main_loop` 앞쪽을 옮긴 것)
struct BootIni {
    pers: usbmenu::Persist,
    scsi_dirty: Option<&'static shell::scsihd::Dirty>,
    vol: Option<BootVol>,
    ini: Settings,
    sc_moved: bool,
    sc_file_last: u32,
    fw_turbor: bool,
}

/// 부팅 장치 켜짐 값 묶음 — 설정 파일(INI)의 카트리지·소리·화면 장치 스위치 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::boot` 준비)
struct BootDevices {
    /// Philips NMS-1205 Music Module (`Cart1Special=125`, 슬롯 A)
    music: bool,
    /// Sony HBI-55 (`Cart1Special=162`, 슬롯 A)
    hbi55: bool,
    /// Philips NMS1210 RS-232C (`Cart1Special=165`, 슬롯 A)
    rs232: bool,
    /// SCSI 카트리지 (`Cart1Special=145` Gouda · `150..153` MEGA-SCSI · `154..157` WAVE-SCSI, 슬롯 A — 값은 종류 45·50~57) — 다른 특수 카트리지와 같은 키라 하나만
    scsi: Option<u8>,
    /// Dual MSX PSG (`Cart1Special=175`)
    dual_psg: bool,
    /// Makoto (YM2608, `Cart1Special=176`)
    makoto: bool,
    /// Gfx9000 카트리지 (슬롯 B, `Cart2Special=158`)
    gfx9000: bool,
    /// X86 Multimedia 카트리지 (`Cart1Special=170`, 슬롯 A) — 소리 2Ch~2Fh (MP3 → 믹서 MMX 채널)
    mmedia_cart: bool,
    /// FM Towns 음원 (MSX 포트 18h~1Dh, `SwFMTowns=2`) — 슬롯 안 씀
    fm_towns: bool,
}

impl BootDevices {
    /// 설정 파일 값에서 만든다 (특수 카트리지 값은 표의 종류에서 9.0.23 `sp_code` 로, `settings::*_KIND`)
    fn from_ini(ini: &Settings) -> Self {
        BootDevices {
            music: ini.music_module == Some(true),
            hbi55: ini.hbi55 == Some(true),
            rs232: ini.rs232 == Some(true),
            scsi: ini.scsi.filter(|&n| settings::is_scsi_special(n)),
            dual_psg: ini.dual_psg == Some(true),
            makoto: ini.makoto == Some(true),
            gfx9000: ini.gfx9000 == Some(true),
            mmedia_cart: ini.mmedia == Some(true),
            fm_towns: ini.fm_towns == Some(2),
        }
    }
}

/// 부팅 네트워크 계획 묶음 — 네트워크 카트리지 스위치·무선 파일·호스트 설정 (9.0.23 `fe_net.inc`)
struct BootNet {
    /// 무선 접속 정보 파일 `DRV\ATH10K.INI` (설정에 공유기가 없을 때 쓴다)
    ath_ini: Option<shell::wifiwin::Ath10kIni>,
    /// 카트리지 자리·스위치 계획
    net_plan: settings::NetPlan,
    /// 무선이 꺼진 까닭 (무선 창이 알림)
    wifi_off: shell::wifiwin::WifiOff,
    /// 네트워크 카트리지를 꽂을 계획인가
    net_cart: bool,
    /// 네트워크 호스트에 주는 설정 (호스트가 필요 없으면 `None`)
    net_setup: Option<io_boot::NetSetup>,
    /// 무선 카드 목록 (둘 이상일 때만 채움 — 무선 창의 "무선 카드" 줄)
    wifi_cards: shell::wificard::Cards,
    /// 이 PC 의 지문 (카드와 상관없이 — 고른 카드를 PC 마다 기억하는 데)
    wifi_pc: [u8; 8],
}

/// 네트워크 카트리지·무선 파일·호스트 설정을 정한다 (`main_loop` 앞쪽을 옮긴 것). 펌웨어·보드 파일은 USB 를 넘겨받기 전에(펌웨어 길로) 읽어 둔다.
fn boot_net(t: &BspToken, vol: &Option<BootVol>, ini: &mut Settings, tsc_hz: u64) -> BootNet {
    let ath_ini = vol
        .as_ref()
        .and_then(|v| read_drv(t, v, "DRV\\ATH10K.INI", 512))
        .map(|b| shell::wifiwin::parse_ath10k_ini(b));
    let net_plan = ini.net_plan();
    let wifi_wanted = net_plan.wifi_wanted();
    // 무선 칩 찾기 (PCI 먼저 — 그 칩의 파일만 읽는다). PCI 목록을 못 얻으면 예전처럼 모든 칩 표의 파일을 읽는다
    let ms = |t0: u64| (hal::time::tsc() - t0) / (tsc_hz / 1000).max(1);
    let mut present: Option<io_boot::WifiPresent> = None;
    let mut block = false;
    let mut wifi_cards = shell::wificard::Cards::new();
    let mut wifi_pc = [0u8; 8];
    let mut usb_chosen = false;
    if wifi_wanted && let Some(v) = vol.as_ref() {
        bootlog::diag_stage("wifi.find");
        let t0 = hal::time::tsc();
        let mut pcis = [None; 256];
        let np = hal::uefi::bus::pci_devices(t, &mut pcis);
        let w = (np > 0).then(|| io_boot::wifi_present(&pcis[..np]));
        // 무선 카드가 둘 이상이면 하나만 고른다 (이 PC 에 기억한 카드, 없으면 기본 카드 = 지금까지 쓰던 첫 카드). 고른 카드의 설정이 이름 없는 키로 오고, 그 칩의 파일만 읽는다
        let w = match pick_wifi_card(t, v, &pcis[..np], ini, &mut wifi_cards, &mut wifi_pc, &mut usb_chosen) {
            Some(d) => Some(io_boot::wifi_present(&[Some(d)])),
            None => w,
        };
        match w.and_then(|w| w.dev) {
            Some(d) => bootlog::diag_note(format_args!(
                "wifi.find: {:04x}:{:04x} at {}:{}.{} (pci {} devices) in {} ms",
                d.vendor, d.device, d.bus, d.dev, d.func, np, ms(t0)
            )),
            None => bootlog::diag_note(format_args!("wifi.find: no Wi-Fi device (pci {} devices) in {} ms", np, ms(t0))),
        }
        present = w;
        let dev = w.and_then(|w| w.dev);
        // 시험판 전용: 무선 칩이 없으면 QEMU 시험 장치(edu 1234:11E8)를 무선 블록 자리로 내놓는다 — QEMUTEST 시험 블록만 맡을 수 있다 (drvboot)
        // 드라이버 블록 (USB `DRV\WIFI\<블록>\`) — 이 칩을 맡는 블록이 있으면 고르고 올려 둔다
        if let Some(d) = dev {
            bootlog::diag_stage("wifi.load");
            let t0 = hal::time::tsc();
            block = drvboot::wifi_block(t, v, &d, ini.wifi_drv_test == Some(true));
            bootlog::diag_note(format_args!("wifi.load: block={} in {} ms", u8::from(block), ms(t0)));
        }
        // USB 무선 동글 블록 (`DRV\WIFI\` 에 `Ids=USB:` 블록이 있으면 올려 둔다 — 동글은 USB 를 넘겨받은 뒤 열거되므로 꽂혀 있는지는 IO 쪽이 본다)
        let t1 = hal::time::tsc();
        let usb_block = drvboot::usb_wifi_block(t, v, usb_chosen);
        bootlog::diag_note(format_args!("wifi.load: usb_block={} chosen={} in {} ms", u8::from(usb_block), u8::from(usb_chosen), ms(t1)));
        // 부팅 자동 접속 계획 + 이 PC 의 빠른 다시 접속 기억 (블록·붙박이 드라이버 모두) — 칩이 켜지자마자 IO 코어가 접속
        if dev.is_some() || present.is_none() || usb_block {
            drvboot::wifi_fast_boot(t, v, dev.as_ref(), ini);
        }
        bootlog::diag_stage("wifi.read");
    }
    let wifi_read_t0 = hal::time::tsc();
    // 칩이 이 PC 에 있나 (PCI 목록이 없으면 모두 있다고 본다 — 예전과 같이 다 읽음)
    let here = |mask: fn(&io_boot::WifiPresent) -> u32, i: usize| present.as_ref().is_none_or(|p| mask(p) & (1 << i) != 0);
    // 없는 칩의 파일은 읽지 않고 있는지만 본다 (무선 창의 "파일 없음/장치 없음" 알림이 예전과 같게)
    let exists = |v: &BootVol, path: &str| v.size(t, path).is_some_and(|n| n > 0);
    // Realtek·MediaTek 칩 표(`io_boot::RTW_CHIPS`·`MT_CHIPS`)의 칩마다 파일이 둘 다 있으면 드라이버에 넘긴다 (칩이 있는 PC 에서만 쓰임). 하나도 없으면 Qualcomm 만.
    let rtw_files = if wifi_wanted {
        vol.as_ref().and_then(|v| {
            let mut any = block;
            for (i, c) in io_boot::RTW_CHIPS.iter().enumerate() {
                if !here(|p| p.rtw, i) {
                    any |= exists(v, c.fw_file) && exists(v, c.phy_file);
                    continue;
                }
                let Some(fw) = read_drv(t, v, c.fw_file, 300_000) else { continue };
                let Some(phy) = read_drv(t, v, c.phy_file, 256_000) else { continue }; // 8822B 표는 조건째 담아 170 KB
                io_boot::set_rtw_files(i, &*fw, &*phy);
                any = true;
            }
            // MediaTek 칩 표(`io_boot::MT_CHIPS`)도 같은 방식: 패치·RAM 펌웨어가 둘 다 있으면 넘긴다 (MT7922 RAM 은 1.2 MB)
            for (i, c) in io_boot::MT_CHIPS.iter().enumerate() {
                if !here(|p| p.mt, i) {
                    any |= exists(v, c.patch_file) && exists(v, c.ram_file);
                    continue;
                }
                let Some(patch) = read_drv(t, v, c.patch_file, 300_000) else { continue };
                let Some(ram) = read_drv(t, v, c.ram_file, 1_500_000) else { continue };
                io_boot::set_mt_files(i, &*patch, &*ram);
                any = true;
            }
            // 인텔 칩 표(`io_boot::IWL_CHIPS`): 줄마다 펌웨어 후보 셋(cc-a0 / QuZ·Qu-b0·Qu-c0 / so·ty·ma 의 gf·hr·gf4) + 같은 칸 PNVM —
            // 있는 것만 넘기고 칩이 HW_REV·RF 번호로 고른다. 같은 이름은 한 번만 읽고, 없는 파일에 잡은 메모리는 다음 이름에 다시 쓴다
            // (펌웨어 한 개 1.4~1.8 MB, PNVM 은 수십 KB).
            let mut spare: Option<&'static mut [u8]> = None;
            let mut spare_small: Option<&'static mut [u8]> = None;
            let slots = |c: &io_boot::IwlChip| -> [(usize, &'static str); 6] {
                [(0, c.fw_files[0]), (1, c.fw_files[1]), (2, c.fw_files[2]), (3, c.pnvm_files[0]), (4, c.pnvm_files[1]), (5, c.pnvm_files[2])]
            };
            for (ci, c) in io_boot::IWL_CHIPS.iter().enumerate() {
                for (slot, name) in slots(c) {
                    if name.is_empty() {
                        continue;
                    }
                    // 이 이름을 쓰는 칩이 이 PC 에 없으면 읽지 않는다 (있는지만 봄)
                    let needed = io_boot::IWL_CHIPS.iter().enumerate().any(|(cj, cc)| here(|p| p.iwl, cj) && slots(cc).iter().any(|x| x.1 == name));
                    if !needed {
                        any |= slot < 3 && exists(v, name);
                        continue;
                    }
                    let seen = io_boot::IWL_CHIPS[..ci].iter().any(|p| slots(p).iter().any(|x| x.1 == name));
                    if seen {
                        continue;
                    }
                    let big = slot < 3;
                    let pool = if big { &mut spare } else { &mut spare_small };
                    let Some(buf) = pool.take().or_else(|| hal::uefi::alloc_pages(t, if big { 2_000_000 } else { 300_000 }, false)) else { continue };
                    match v.read(t, name, buf) {
                        Ok(n) if n > 0 => {
                            let data: &'static [u8] = &buf[..n];
                            for (cj, cc) in io_boot::IWL_CHIPS.iter().enumerate() {
                                for (fj, nn) in slots(cc) {
                                    if nn == name {
                                        io_boot::set_iwl_files(cj, fj, data);
                                    }
                                }
                            }
                            any |= big;
                        }
                        _ => *pool = Some(buf),
                    }
                }
            }
            any.then_some(())
        })
    } else {
        None
    };
    let wifi_files = if wifi_wanted {
        vol.as_ref().and_then(|v| {
            // Qualcomm 칩이 없으면 900 KB 펌웨어는 읽지 않는다 (있는지만 보고 빈 것으로 — 칩이 없으면 쓰이지 않는다)
            let qca = present.as_ref().is_none_or(|p| p.qca);
            let (fw, b2) = if qca {
                // QCA6174(003E·0041)는 진짜 QCA6174 hw3.0 파일(`ATH10K_QCA6174`)을 먼저 — 릴리스에는 블록 폴더 DRV\WIFI\QCA6174\ 안에 이미 들어 있다. 없으면 옛 DRV\ATH10K\ (QCA9377 용)
                let q6174 = present.as_ref().is_some_and(|p| matches!(p.qca_dev, 0x003E | 0x0041));
                // (펌웨어, 보드) 경로 쌍 — 블록 폴더의 것을 먼저, 그다음 DRV 바로 아래, 없으면 옛 DRV\ATH10K\ (QCA9377 용)
                const NEW: [(&str, &str); 2] = [
                    ("DRV\\WIFI\\QCA6174\\ATH10K_QCA6174\\firmware-6.bin", "DRV\\WIFI\\QCA6174\\ATH10K_QCA6174\\board-2.bin"),
                    ("DRV\\ATH10K_QCA6174\\firmware-6.bin", "DRV\\ATH10K_QCA6174\\board-2.bin"),
                ];
                let pick = if q6174 { NEW.iter().copied().find(|(f, b)| exists(v, f) && exists(v, b)) } else { None };
                match pick {
                    Some((f, b)) => {
                        bootlog::diag_note(format_args!("wifi.read: QCA6174 files from {f}"));
                        (read_drv(t, v, f, 900_000).map(|b| &*b), read_drv(t, v, b, 400_000))
                    }
                    None => (read_drv(t, v, "DRV\\ATH10K\\firmware-6.bin", 900_000).map(|b| &*b), read_drv(t, v, "DRV\\ATH10K\\board-2.bin", 400_000)),
                }
            } else {
                (exists(v, "DRV\\ATH10K\\firmware-6.bin").then_some(&[][..]), None)
            };
            match (fw, b2) {
                (Some(fw), b2) => Some(io_boot::WifiSetup {
                    fw,
                    board2: b2.map_or(&[][..], |b| &*b),
                }),
                // Qualcomm 파일이 없어도 Realtek·MediaTek 파일이 있으면 무선 서비스는 켠다 (Qualcomm 칩이 없으면 그 쪽은 알아서 꺼짐)
                (None, _) if rtw_files.is_some() => Some(io_boot::WifiSetup {
                    fw: &[],
                    board2: &[],
                }),
                _ => None,
            }
        })
    } else {
        None
    };
    if wifi_wanted {
        bootlog::diag_note(format_args!("wifi.read: built-in files in {} ms", ms(wifi_read_t0)));
    }
    // 무선 스위치를 부팅 때부터 IO 코어에 (메인 고리가 나중에 같은 값을 다시 넣음) — 칩이 켜지자마자 접속·주소 받기가 시작되게. 유선은 지금처럼 나중에
    io_boot::NetProxy::set_switches(false, net_plan.wifi_on);
    let wifi_files = wifi_files.filter(|_| net_plan.wifi_wanted());
    let wifi_off = if !wifi_wanted {
        shell::wifiwin::WifiOff::NotEnabled
    } else if wifi_files.is_none() {
        shell::wifiwin::WifiOff::NoFiles
    } else {
        shell::wifiwin::WifiOff::NoDevice
    };
    // N3: 네트워크 카트리지 (유선 X86Ethernet·무선 x86wifi 를 두 슬롯에 함께 꽂을 수 있음 — 마스터님 결정 2026-11-28; 같은 컨트롤러의 USB 랜·PCI 랜, 무선이 서면 무선랜으로 통신).
    // 호스트(드라이버)는 스위치와 상관없이 랜카드가 있으면 미리 켠다(2026-11-29). 켜지는 것은 스위치 + 그 드라이버가 동작하는 카트리지 하나(`cartctl::net_on_slot`)
    let net_cart = net_plan.any();
    // 수동 주소(`NetManual=1` + `NetIP`…, 없으면 DHCP)·부팅 때 주소 기다리는 시간(`NetBootWait` 초)
    let net_setup = net_plan.host_wanted().then(|| io_boot::NetSetup {
        manual: (ini.net_manual == Some(true)).then(|| io_boot::Manual {
            ip: ini.net_ip.unwrap_or([0; 4]),
            mask: ini.net_mask.unwrap_or([255, 255, 255, 0]),
            gw: ini.net_gw.unwrap_or([0; 4]),
            dns: ini.net_dns.unwrap_or([0; 4]),
        }),
        // 무선 주소가 아직 없으면 예전에 같이 쓰던 값
        wifi_manual: (ini.net_w_manual.or(ini.net_manual) == Some(true)).then(|| {
            let old = ini.net_w_manual.is_none();
            let pick = |w: Option<[u8; 4]>, e: Option<[u8; 4]>| if old { e } else { w };
            io_boot::Manual {
                ip: pick(ini.net_w_ip, ini.net_ip).unwrap_or([0; 4]),
                mask: pick(ini.net_w_mask, ini.net_mask).unwrap_or([255, 255, 255, 0]),
                gw: pick(ini.net_w_gw, ini.net_gw).unwrap_or([0; 4]),
                dns: pick(ini.net_w_dns, ini.net_dns).unwrap_or([0; 4]),
            }
        }),
        last: last_lease(t, ini.net_lease),
        wifi_last: last_lease(t, ini.net_w_lease),
        boot_wait_ms: u32::from(
            ini.net_boot_wait
                .unwrap_or(shell::netwin::BOOT_WAIT_DEFAULT),
        ) * 1000, // 9.0.23 기본 15 초
        wifi: wifi_files,
    });
    BootNet {
        ath_ini,
        net_plan,
        wifi_off,
        net_cart,
        net_setup,
        wifi_cards,
        wifi_pc,
    }
}

/// 무선 카드가 둘 이상인 PC (부팅 때, 메인 코어): 카드 목록을 만들고 켤 카드 하나를 골라 `io_boot` 에 알린다. 고른 카드 (하나뿐이면 `None` — 예전 그대로)
fn pick_wifi_card(
    t: &BspToken,
    v: &BootVol,
    pcis: &[Option<hal::uefi::bus::PciDev>],
    ini: &mut Settings,
    cards: &mut shell::wificard::Cards,
    pc: &mut [u8; 8],
    usb_chosen: &mut bool,
) -> Option<hal::uefi::bus::PciDev> {
    use shell::wificard::{Card, CardId, Drv, MAX_CARDS};
    let mut cl = [None; MAX_CARDS];
    let nc = io_boot::wifi_cards(pcis, &mut cl);
    // USB 무선 동글 (펌웨어가 본 USB 장치 중 `DRV\WIFI\` 의 USB 블록이 맡는 것) — PCIe 카드 뒤에 붙는다
    let mut ud = [None; 2];
    let nu = if nc < MAX_CARDS { drvboot::usb_wifi_dongles(t, v, &mut ud[..(MAX_CARDS - nc).min(2)]) } else { 0 };
    if nc + nu < 2 {
        return None;
    }
    let id = |d: &hal::uefi::bus::PciDev| CardId { vendor: d.vendor, device: d.device, bus: d.bus as u8, dev: d.dev as u8, func: d.func as u8, usb: None };
    for d in cl[..nc].iter().flatten() {
        cards.push(Card { id: id(d), chip: io_boot::wifi_card_name(d.vendor, d.device), drv: Drv::BuiltIn });
    }
    drvboot::wifi_card_blocks(t, v, cards);
    for &(u, chip) in ud[..nu].iter().flatten() {
        cards.push(Card { id: CardId::usb_card(u.vid, u.pid, u.port, u.route), chip, drv: Drv::Block(u.ver) });
    }
    // 이 PC 의 지문 (무선 칩 번호는 넣지 않음 — 어느 카드를 골라도 같은 PC)
    let uuid = hal::uefi::smbios_structs(t).and_then(drvmgr::fp::smbios_uuid);
    *pc = drvmgr::fp::pc_fingerprint(uuid, 0, 0, 0, 0);
    let mem = ini.wifi_card_of_pc(*pc);
    let at = mem.and_then(|m| cards.find(m));
    cards.set_boot(at.unwrap_or(0));
    for i in 0..cards.len() {
        if let Some(c) = cards.get(i)
            && let Some((port, route)) = c.id.usb
        {
            bootlog::diag_note(format_args!(
                "wifi.cards #{} {} {:04x}:{:04x} where=usb-p{}.{:x} drv={}",
                i,
                c.chip,
                c.id.vendor,
                c.id.device,
                port,
                route,
                match c.drv {
                    Drv::Block(v) => if v == 1 { "block-v1" } else { "block" },
                    Drv::BuiltIn => "built-in",
                }
            ));
        } else if let Some(c) = cards.get(i) {
            bootlog::diag_note(format_args!(
                "wifi.cards #{} {} {:04x}:{:04x} at {:02x}:{:02x}.{:x} where=internal-pcie drv={}",
                i,
                if c.chip.is_empty() { "?" } else { c.chip },
                c.id.vendor,
                c.id.device,
                c.id.bus,
                c.id.dev,
                c.id.func,
                match c.drv {
                    Drv::Block(_) => "block",
                    Drv::BuiltIn => "built-in",
                }
            ));
        }
    }
    let chosen = cards.get(cards.boot).map(|c| c.id).unwrap_or_default();
    let default = cards.get(0).map(|c| c.id).unwrap_or_default();
    let owner = ini.net_card.unwrap_or(default);
    let swapped = ini.use_wifi_card(chosen, default);
    bootlog::diag_note(format_args!(
        "wifi.card chosen=#{} id={} why={} (only this card starts, {} other(s) stay off)",
        cards.boot,
        chosen.text().as_str(),
        match (mem, at) {
            (Some(_), Some(_)) => "pc-memory",
            (Some(_), None) => "pc-memory-card-gone,default",
            _ => "default",
        },
        cards.len() - 1
    ));
    if swapped {
        bootlog::diag_note(format_args!("wifi.card switch start from={} to={} (per-card settings swapped)", owner.text().as_str(), chosen.text().as_str()));
    }
    // 고른 카드가 USB 동글이면 PCIe 카드는 고르지 않는다 (IO 쪽이 동글을 먼저 켜고, 안 되면 같은 부팅에서 기본 PCIe 카드)
    if chosen.usb.is_some() {
        *usb_chosen = true;
        return None;
    }
    cl.get(cards.boot).copied().flatten().inspect(io_boot::set_wifi_card)
}

/// 부팅 롬 묶음 — 부팅 USB 를 넘겨받기 전에(펌웨어로 읽을 수 있을 때) 읽어 둔 장치 롬 (메뉴에서 기종을 바꾸면 넘겨받은 USB 에서 다시 읽는다)
struct BootRoms {
    /// MoonSound 웨이브 롬
    moon_rom: Option<&'static mut [u8]>,
    /// Makoto 리듬 롬
    makoto_rom: Option<&'static mut [u8]>,
    /// Music Module 롬
    music_rom: Option<&'static mut [u8]>,
    /// Gouda SCSI 롬
    gouda_rom: Option<&'static mut [u8]>,
    /// X86 Network 롬
    net_rom: Option<&'static mut [u8]>,
    /// X86 Multimedia 롬
    mm_rom: Option<&'static mut [u8]>,
    /// X86MSX 가상 하드 버전 (설정의 2 = Nextor 2.x · 3 = Nextor 3.x)
    vhd_ver: Option<u8>,
    /// X86MSX 가상 하드의 Nextor 롬과 길이
    vhd_rom: Option<(&'static mut [u8], usize)>,
}

impl BootRoms {
    /// 기종·장치 켜짐 값에 맞춰 필요한 롬만 읽는다 (볼륨이 없으면 모두 `None`, MoonSound 는 못 찾으면 `spec` 의 빠진 롬에 이름을 적는다)
    fn read(
        t: &BspToken,
        vol: &Option<BootVol>,
        fw_rd: Reader<'_>,
        spec: &mut Spec<'_>,
        ini: &Settings,
        dv: &BootDevices,
        net_cart: bool,
    ) -> BootRoms {
        // MoonSound 웨이브 롬: 부팅 USB 를 넘겨받기 전에(펌웨어로 읽을 수 있을 때) 읽어 둔다(메뉴에서 기종을 바꾸면 넘겨받은 USB 에서 다시)
        let moon_rom = read_moon(t, fw_rd, spec);
        let makoto_rom = if vol.is_some() && dv.makoto {
            read_makoto_rom(t, fw_rd)
        } else {
            None
        };
        let music_rom = if vol.is_some() && dv.music {
            read_music_rom(t, fw_rd)
        } else {
            None
        };
        let gouda_rom = if vol.is_some() && dv.scsi == Some(45) {
            read_gouda_rom(t, fw_rd)
        } else {
            None
        };
        let net_rom = if vol.is_some() && net_cart {
            read_net_rom(t, fw_rd)
        } else {
            None
        };
        let mm_rom = if vol.is_some() && dv.mmedia_cart {
            read_mm_rom(t, fw_rd)
        } else {
            None
        };
        // X86MSX 가상 하드(Cart1Special=149 Nextor 2.x / 173 Nextor 3.x)의 Nextor 롬 — 펌웨어로 읽을 수 있을 때(넘겨받기 전)에 읽어 둔다. 롬이 없으면 이 카트리지는 안 꽂는다
        // (메뉴에서 X86MSX.VHD 폴더를 고르면 설정에 Cart1Special 이 없어도 Nextor 2.x 로 꽂기 때문에, 파일이 있으면 늘 읽어 둔다 — 없으면 아무 일 없음)
        let vhd_ver = ini.vhd.filter(|&v| v == 2 || v == 3);
        let vhd_rom = if vol.is_some() {
            vhdboot::read_nextor_rom(t, fw_rd, vhd_ver.unwrap_or(2))
        } else {
            None
        };
        BootRoms {
            moon_rom,
            makoto_rom,
            music_rom,
            gouda_rom,
            net_rom,
            mm_rom,
            vhd_ver,
            vhd_rom,
        }
    }
}
/// 저장용 자리를 잡고 부팅 볼륨에서 설정을 읽는다. 자리를 못 잡으면 `None`
fn boot_ini(t: &BspToken, usb: Option<io_boot::Storage>, tsc_hz: u64) -> Option<BootIni> {
    // 저장용 자리(설정 글·단축키 글·기종별 설정 기록·묶음 작업 자리, 예전의 정적 칸 `INI_OUT`·`SC_OUT`·`ENVS`·`ARC`)와 SCSI 하드 바뀐 조각 표(예전의 `SCSI_DIRTY`)
    let Some(mut pers) = usbmenu::Persist::new(t) else {
        say(t, format_args!("out of memory - cannot start\n"));
        return None;
    };
    let scsi_dirty: Option<&'static shell::scsihd::Dirty> =
        boxed_static(t, shell::scsihd::Dirty::new()).map(|d| &*d);

    // ---- 설정 (S2b ②): 루트 x86msx.ini 가 먼저, 그 파일에 없는 설정만 예전 시험용 표식 파일(MACHINE·USBIO·DISKWRITE·MOUSE.TXT)
    bootlog::diag_stage("ini.read");
    // 기종을 바꿔 다시 켤 때는 넘겨받은 USB 로 읽는다
    let vol = match usb {
        Some(st) => match BootVol::usb(t, st, tsc_hz) {
            Ok(v) => Some(v),
            Err(_) => {
                say(t, format_args!("out of memory - cannot start\n"));
                return None;
            }
        },
        None => match BootVolume::open(t) {
            Ok(v) => Some(BootVol::Fw(v)),
            Err(e) => {
                bootlog::diag_warn(format_args!(
                    "boot volume not readable ({e:?}) - settings, machines and ROMs cannot be read; built-in defaults are used"
                ));
                None
            }
        },
    };
    // 설정: 부팅 USB 루트의 x86msx.ini (9.0.23 과 같은 파일, 64 KiB). 우선순위·예전 R 파일 한 번 합치기는 `settings::choose`
    let mut ini_buf = hal::uefi::alloc_pages(t, settings::READ_MAX, false);
    let old_buf = hal::uefi::alloc_pages(t, settings::READ_MAX, false);
    let c_old_buf = hal::uefi::alloc_pages(t, settings::READ_MAX, false);
    let work = hal::uefi::alloc_pages(t, settings::MERGE_MAX, false);
    let mut ini_found = false; // 설정 파일을 읽었나
    let mut save_soon = false;
    let mut ini_read = Settings::default();
    match (
        vol.as_ref(),
        ini_buf.as_deref_mut(),
        old_buf,
        c_old_buf,
        work,
    ) {
        (Some(v), Some(rb), Some(ob), Some(cb), Some(work)) => {
            // 파일이 없으면 길이 0, 있는데 못 읽으면 `None`
            let read = |p: &str, b: &mut [u8]| match v.read(t, p, b) {
                Ok(n) => Some(n),
                Err(hal::uefi::file::Error::NotFound) => Some(0),
                Err(e) => {
                    bootlog::diag_warn(format_args!("{p} read failed ({e:?}) - ignored"));
                    None
                }
            };
            let root = read(settings::FW_PATH, rb);
            if root.is_none() {
                pers.no_save = true; // 있는 설정을 덮어쓰지 않음
            }
            let old = read(settings::OLD_R_FW_PATH, ob).unwrap_or(0);
            // msxemulator.ini 는 다른 설정 파일이 없을 때만
            let c_old = if root == Some(0) && old == 0 {
                read(settings::C_OLD_FW_PATH, cb).unwrap_or(0)
            } else {
                0
            };
            let root = root.unwrap_or(0);
            match settings::choose(
                Some(&rb[..root]),
                Some(&ob[..old]),
                Some(&cb[..c_old]),
                work,
            ) {
                Some(c) if c.len > 0 => {
                    let text = &work[..c.len];
                    bootlog::diag_note(format_args!(
                        "settings read (root {root}, old {old}, msxemulator {c_old} bytes)"
                    ));
                    ini_found = true;
                    save_soon = c.save_soon;
                    pers.places.parse_text(text); // 파일 고르기 창의 마지막 폴더
                    pers.envs.parse_text(text); // 기종별 기록 (Env<n>·EnvV<n>·Cmos<n>·Rs2…, 9.0.23 `env_parse`)
                    match settings::keep_lines(text, pers.keep) {
                        Some(n) => pers.keep_len = n,
                        None => pers.no_save = true,
                    }
                    if c.mark_old {
                        pers.set_old(&ob[..old]);
                    }
                    ini_read = Settings::parse(text);
                    // 9.0.23 처럼 화면·소리 출력 장치의 저장값은 쓰지 않음 (fe.c `VideoOut`·`AudioOut` → 0)
                    (ini_read.video_out, ini_read.audio_out) = (None, None);
                }
                Some(_) => {
                    bootlog::diag_note(format_args!("no settings file - defaults"));
                    save_soon = true; // 9.0.23 처럼 설정 파일이 없으면 새로 만듦
                }
                None => pers.no_save = true,
            }
        }
        _ => pers.no_save = true,
    }
    if pers.no_save {
        bootlog::diag_warn(format_args!(
            "settings will not be saved this time (existing file could not be read)"
        ));
    }
    // 9.0.23 `fe_restore`: 설정 파일을 읽었으면 단축키 글 파일 `Keyboard Config\X86MSX.shortcuts` 를 따르고(있으면 INI 보다 그것),
    // `ShortcutsVer` 에 따라 한 번씩 옮긴다(`sc_force_vol` … `sc_apply_5282`). 설정 파일이 없으면 9.0.23 처럼 둘 다 하지 않음.
    // 바뀌었으면 곧 저장한다(9.0.23 `settings_changed`)
    let mut sc_moved = false;
    // 단축키 글 파일에 마지막으로 쓴(읽은) 글의 합 (9.0.23 `sc_file_sum`): 파일을 읽었으면 읽은 그대로의 글, 아니면 0 — 설정을 저장할 때 글이 다르면 파일을 만들거나 덮어씀
    let mut sc_file_last = 0u32;
    if let (true, Some(v), Some(b)) = (ini_found, vol.as_ref(), ini_buf) {
        let file = match v.read(t, shell::shortcuts::FW_FILE, b) {
            Ok(n) if n > 0 => {
                bootlog::diag_note(format_args!(
                    "{} read ({n} bytes)",
                    shell::shortcuts::FW_FILE
                ));
                Some(&b[..n.min(shell::shortcuts::FILE_MAX)])
            }
            _ => None,
        };
        if let Some(f) = file {
            let mut sc = ini_read.shortcuts.unwrap_or_default();
            sc.load_file(f);
            sc_file_last = pers.sc_file_sum(&sc);
        }
        sc_moved = ini_read.shortcuts_boot(file);
    }
    sc_moved |= save_soon; // 루트에 아직 없는 설정(가져옴·합침)은 곧 저장
    // 기종 상태 저장 모드 (9.0.23 `resume_boot` — 부팅 때 정해져 그 세션 내내 고정, 기록 묶음이 이것으로 갈림)
    let (resume_on1, resume_on2) = ini_read.resume_flags();
    pers.envs
        .set_resume(ini_read.resume_mode(), resume_on1, resume_on2);
    let ini = ini_read;
    bootlog::configure(ini.log_boot != Some(false)); // LogBoot=0 이 아니면 기록 파일을 남긴다
    let fw_turbor = ini.fw_switch == Some(true);
    Some(BootIni {
        pers,
        scsi_dirty,
        vol,
        ini,
        sc_moved,
        sc_file_last,
        fw_turbor,
    })
}

/// 부팅 둘째 단계가 돌려주는 묶음 — 고른 기종의 폴더 이름·사양·설정 파일을 읽었는지
struct BootMachine {
    name: &'static str,
    spec: Spec<'static>,
    cfg_file: bool,
}

/// 설정(`Machine=`)의 기종을 부팅 볼륨에서 읽는다. 못 읽으면 C-BIOS, 그것도 안 되면 내장본, 그것마저 안 되면 `None`
/// 고른 기종을 못 읽어 기본 기종으로 켰나 (MSX 화면이 나올 때 한 번 알림)
static MACHINE_FELL_BACK: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

fn boot_machine(
    t: &BspToken,
    vol: &Option<BootVol>,
    ini: &Settings,
    fw_turbor: bool,
) -> Option<BootMachine> {
    let mut fw_rd = |p: &str, b: &mut [u8]| vol.as_ref().and_then(|v| v.read(t, p, b).ok());
    // ---- 기종 (설정 Machine= / MACHINE.TXT 의 기종 폴더, 없으면 C-BIOS — 9.0.23 machine_load 와 같은 규칙)
    let mut name: &'static str = match ini.machine() {
        Some(m) => static_str(t, m).unwrap_or(FALLBACK_MACHINE),
        None => FALLBACK_MACHINE,
    };
    bootlog::diag_stage("machine.load");
    bootlog::diag_note(format_args!("machine: \"{name}\""));
    // 기종 롬 SHA-1 기억 (9.0.23 `rom_find_cb`·`rom_seen_cb`): 부팅 볼륨에서만 (시작 메뉴에서 기종을 바꿀 때는 이름으로만 — 대조 점검 59번)
    let mut rsha = shell::romsha::RomSha::new();
    let mut boot_sha = vol.as_ref().map(|v| BootSha::new(t, v));
    let (spec, cfg_file) = match load_machine(
        t,
        if vol.is_some() {
            Some(&mut fw_rd)
        } else {
            None
        },
        name,
        fw_turbor,
        boot_sha.as_mut().map(|io| ShaCtx { rs: &mut rsha, io }),
    ) {
        Ok(s) => s,
        Err(e) => {
            say(
                t,
                format_args!("machine \"{name}\": {e} -> {FALLBACK_MACHINE}\n"),
            );
            // 요청한 기종이 기본 기종(C-BIOS)이 아닌데 못 읽었으면 큰 경고 (조용히 MSX1 로 넘어가 모르고 쓰는 것을 막음 — A묶음 P5)
            if !ieq(name, FALLBACK_MACHINE) {
                MACHINE_FELL_BACK.store(true, core::sync::atomic::Ordering::Relaxed);
                // 타이틀 아래의 문제 줄 (준비 글은 화면에 안 나오지만 이것은 알려야 한다)
                let mut line = PathBuf::new();
                line.push("Machine \"").push(name).push("\" could not be loaded - starting ").push(FALLBACK_MACHINE).push(" (MSX1) instead");
                titleboot::problem(line.as_str());
                bootlog::diag_warn(format_args!(
                    "machine \"{name}\" could not be loaded ({e}) - starting {FALLBACK_MACHINE} (MSX1) instead! NOT the machine you asked for"
                ));
            } else {
                bootlog::diag_note(format_args!(
                    "{FALLBACK_MACHINE}: not found on the boot USB - using the built-in copy"
                ));
            }
            name = FALLBACK_MACHINE;
            // 기본 기종도 못 읽으면 내장본만으로 (늘 됨)
            match load_machine(
                t,
                if vol.is_some() {
                    Some(&mut fw_rd)
                } else {
                    None
                },
                FALLBACK_MACHINE,
                fw_turbor,
                boot_sha.as_mut().map(|io| ShaCtx { rs: &mut rsha, io }),
            ) {
                Ok(s) => s,
                Err(_) => match load_machine(t, None, FALLBACK_MACHINE, fw_turbor, None) {
                    Ok(s) => s,
                    Err(e) => {
                        say(t, format_args!("embedded machine: {e}\n"));
                        bootlog::diag_warn(format_args!(
                            "built-in machine failed: {e} - cannot start"
                        ));
                        titleboot::stop(t); // 아래 경고 화면이 보이게 타이틀을 내린다
                        bootlog::hold_warnings(t, 15);
                        return None;
                    }
                },
            }
        }
    };
    let mut spec = spec;
    spec.vdp_choice = ini.vdp_kind.unwrap_or(0).min(2); // 옵션>화면>VDP 종류 (없으면 자동) — 본체 VDP 종류와 위쪽 VRAM 은 기계를 만들 때 정해짐
    Some(BootMachine {
        name,
        spec,
        cfg_file,
    })
}

/// 이번 프레임에 USB 고르기 창으로 할 일 모음 — 구조조정 P4 5-A: 지역 변수 `want_disk`·`want_media`·`want_hd2`·`want_vhd`·`want_cart`·`recent_auto` 를 묶음.
/// 프레임마다 `Want::default()` 로 비우고, 메뉴·단축키 동작이 켜면 아래 고르기 창 블록이 받는다.
#[derive(Default)]
struct Want {
    /// 디스크 넣기 (드라이브 0 = A, 1 = B)
    disk: Option<u8>,
    /// 카세트·하드 넣기: 같은 USB 고르기 창
    media: bool,
    /// `media` 가운데 카세트 창
    tape: bool,
    /// 슬레이브 하드 넣기(`Act::HdInsert(1)`): 같은 고르기 창 — 고른 하드 이미지는 IDE 슬레이브에 (9.0.23 `open_hd2_browser`)
    hd2: bool,
    /// 가상 하드 C~H(0~5)의 폴더 고르기·연결 끊기 (같은 창, `media` 도 켬 — 9.0.23 `open_vhd_browser`)
    vhd: Option<u8>,
    /// 카트리지 넣기 (슬롯 번호)
    cart: Option<u8>,
    /// 최근 파일 열기 (메뉴 번호, 차례) — 아래 고르기 창이 그 파일을 바로 고른다
    recent: Option<(u8, u8)>,
    /// MIDI 전면창의 파일 고르기 (그 기계 틀 칸 — `media` 도 켬). 고르면 그 기기로 연주하고 전면창으로 돌아감
    midi_file: Option<usize>,
}

/// 메뉴 막대(F10)가 한 프레임씩 이어 가는 상태 — 구조조정 P4 5-A: 지역 변수 `mb`·`redraw`·`done`·`mouse_on`·`run` 을 묶음.
/// `App::menu_open` 이 만들고 `App::menu_step` 이 한 프레임씩 돌린다 (`done` 이 서면 끝, `run` = 고른 동작).
struct MenuRun {
    /// 펼쳐 둔 메뉴 막대
    mb: shell::menubar::MenuBar,
    /// 다음 그리기에서 밑그림(MSX 화면)부터 새로 깔고 전체를 올릴지
    redraw: bool,
    /// 메뉴를 닫음
    done: bool,
    /// 마우스가 있어 PC 포인터를 그림
    mouse_on: bool,
    /// 메뉴에서 고른 동작 (아래 창 블록·동작 처리가 받음)
    run: Option<Act>,
}

impl App<'_> {
    /// 음량 올림·내림·무음 (9.0.23 `A_VOL_UP`·`A_VOL_DOWN`·`A_MUTE`) — 창이 떠 있어도 창은 그대로
    fn vol_act(&mut self, a: Act) {
        match a {
            Act::VolUp => {
                (self.menu.vol_undo, self.menu.muted_undo) =
                    (self.audio.mixer.master, self.audio.mixer.master_mute); // 9.0.23 A_VOL_UP: LAlt+↑+↓ 같이 누름이 되돌릴 값
                self.audio.mixer.master = (self.audio.mixer.master + 1).min(100);
                self.audio.mixer.master_mute = false;
                self.disp
                    .toast
                    .f(S::MbVolPct, format_args!("{}", self.audio.mixer.master));
            }
            Act::VolDown => {
                (self.menu.vol_undo, self.menu.muted_undo) =
                    (self.audio.mixer.master, self.audio.mixer.master_mute);
                self.audio.mixer.master = self.audio.mixer.master.saturating_sub(1);
                self.disp
                    .toast
                    .f(S::MbVolPct, format_args!("{}", self.audio.mixer.master));
            }
            Act::Mute => {
                self.audio.mixer.master_mute = !self.audio.mixer.master_mute;
                if self.audio.mixer.master_mute {
                    self.disp.toast.f(S::MbMuted, format_args!(""));
                } else {
                    self.disp
                        .toast
                        .f(S::MbVolPct, format_args!("{}", self.audio.mixer.master));
                }
            }
            _ => {}
        }
    }

    /// 지금 뒤 버퍼를 PNG 로 저장 (`Screenshots`) — 창이 떠 있으면 보이는 그대로 담긴다.
    /// 여기서는 화면을 담아 두기만 한다. 압축과 쓰기는 [`App::shot_step`] 이 프레임마다 조금씩 (MSX·소리가 안 서게)
    fn shot_save(&mut self, t: &BspToken) {
        if self.shot.is_some() {
            return; // 앞 화면을 아직 만드는 중
        }
        self.bg_ready(t);
        let (w, h) = (self.disp.mn.w, self.disp.mn.h);
        let fb = &self.disp.back[..(w * h) as usize];
        let bgr = self.disp.scr.bgr;
        let full = self.cur.shot_full != Some(false);
        let (vdp, lines) = (&self.m.dev.video.vdp, self.disp.scr.disp_lines);
        self.shot = self.rec.shot_bufs(t, w, h).and_then(|(raw, png)| {
            // 보이는 화면 전체 (창·메뉴까지) 또는 MSX 화면만 (512 × 줄 2배)
            let (ow, oh) = if full {
                msx_core::capture::fb_raw(fb, w, h, w, bgr, raw)?
            } else {
                msx_core::capture::vdp_raw(vdp, lines, raw)?
            };
            Some(ShotJob {
                enc: msx_core::capture::PngEnc::new(raw, ow, oh, png)?,
                len: None,
            })
        });
        if self.shot.is_none() {
            shell::wnote::post(shell::wnote::What::Shot, shell::wnote::Fail::Memory);
        }
    }

    /// 화면 저장 한 걸음(프레임마다): 압축을 [`SHOT_SLICE_US`] 만큼만 하고, 다 되면 파일 쓰기를 뒤로 건다
    fn shot_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        vol: Option<&mut dyn usbmenu::Vol>,
    ) {
        use msx_core::capture::PngStep;
        let Some(mut job) = self.shot else {
            return;
        };
        let (w, h) = (self.disp.mn.w, self.disp.mn.h);
        let Some((raw, png)) = self.rec.shot_bufs(t, w, h) else {
            self.shot = None;
            return;
        };
        let Some(n) = job.len else {
            let t0 = hal::time::tsc();
            let end = t0 + tsc_hz / 1_000_000 * SHOT_SLICE_US;
            let state = loop {
                let s = job.enc.step(raw, png, 16 << 10);
                if s != PngStep::More || hal::time::tsc() >= end {
                    break s;
                }
            };
            match state {
                PngStep::More => {}
                PngStep::Done(n) => job.len = Some(n),
                PngStep::Full => {
                    shell::wnote::post(shell::wnote::What::Shot, shell::wnote::Fail::Memory);
                    self.shot = None;
                    return;
                }
            }
            self.shot = Some(job);
            return;
        };
        if self.stsave.as_ref().is_some_and(stsave::StSave::busy) {
            return; // 앞의 뒤 저장이 끝난 다음에
        }
        self.shot = None;
        let mut nm = [0u8; 64];
        let r = with_sink(
            t,
            tsc_hz,
            vol,
            &mut self.link.cap_scratch,
            shell::wnote::What::Shot,
            self.stsave.as_mut(),
            |sink| {
                capsave::save_numbered(
                    sink,
                    shell::wnote::What::Shot,
                    msx_core::capture::SHOT_DIR,
                    msx_core::capture::SHOT_EXT,
                    &png[..n],
                    &mut nm,
                )
            },
        );
        if !self.stsave.as_mut().is_some_and(stsave::StSave::take_deferred) {
            self.disp.toast.saved(r, &nm);
        }
    }

    /// 뒤에서 쓰는 자리를 처음 한 번 잡는다 (못 잡으면 바로 쓰는 길)
    fn bg_ready(&mut self, t: &BspToken) {
        if self.stsave.is_none() {
            self.stsave = stsave::StSave::new(t);
        }
    }

    /// 소리 녹음 시작·끝(저장)
    fn rec_audio_toggle(&mut self, t: &BspToken, tsc_hz: u64, usbio: &mut Option<io_boot::Storage>) {
        self.bg_ready(t);
        if self.rec.wav.is_none() {
            if self.rec.start_audio(t, true) {
                self.disp.toast.f(S::MbAudioStart, format_args!(""));
            } else {
                shell::wnote::post(
                    shell::wnote::What::Audio,
                    shell::wnote::Fail::Memory,
                );
            }
        } else if let Some(cost) = self.rec.wav.is_some().then_some(self.rec.cost)
            && let Some((w, buf)) = self.rec.take_audio()
        {
            let s0 = hal::time::tsc();
            self.disp.toast.now(
                S::MbSavingBg,
                t,
                self.disp.back,
                &self.disp.mn,
                self.disp.scr.bgr,
                self.disp.direct,
                &self.disp.gop,
            );
            let mut nm = [0u8; 64];
            let r = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                with_sink(
                    t,
                    tsc_hz,
                    vol_of(usbio, &mut self.link.fwv),
                    &mut self.link.cap_scratch,
                    shell::wnote::What::Audio,
                    self.stsave.as_mut(),
                    |sink| capsave::audio_finish(sink, &w, buf, &mut nm),
                )
            });
            rec_note("sound", cost, hal::time::tsc() - s0, tsc_hz);
            if !self.stsave.as_mut().is_some_and(stsave::StSave::take_deferred) {
                self.disp.toast.saved(r, &nm);
            }
        }
    }

    /// 영상 녹화 시작·끝(저장)
    fn rec_video_toggle(&mut self, t: &BspToken, tsc_hz: u64, usbio: &mut Option<io_boot::Storage>) {
        self.bg_ready(t);
        if self.rec.vid.is_none() {
            if self.rec.start_video(
                t,
                self.cur.shot_full != Some(false),
                self.disp.scr.disp_lines,
                self.disp.mn.w,
                self.disp.mn.h,
            ) {
                self.disp.toast.f(S::MbVidStart, format_args!(""));
            } else {
                shell::wnote::post(
                    shell::wnote::What::Video,
                    shell::wnote::Fail::Memory,
                );
            }
        } else if let Some(cost) = self.rec.vid.is_some().then_some(self.rec.cost)
            && let Some((mut v, buf)) = self.rec.take_video()
        {
            let s0 = hal::time::tsc();
            self.disp.toast.now(
                S::MbSavingBg,
                t,
                self.disp.back,
                &self.disp.mn,
                self.disp.scr.bgr,
                self.disp.direct,
                &self.disp.gop,
            );
            let mut nm = [0u8; 64];
            let r = blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                with_sink(
                    t,
                    tsc_hz,
                    vol_of(usbio, &mut self.link.fwv),
                    &mut self.link.cap_scratch,
                    shell::wnote::What::Video,
                    self.stsave.as_mut(),
                    |sink| capsave::video_finish(sink, &mut v, buf, &mut nm),
                )
            });
            rec_note("video", cost, hal::time::tsc() - s0, tsc_hz);
            if !self.stsave.as_mut().is_some_and(stsave::StSave::take_deferred) {
                self.disp.toast.saved(r, &nm);
            }
        }
    }

    /// 창·메뉴를 둔 채 하는 단축키 ([`shell::keys::runs_in_place`])
    fn act_in_place(&mut self, t: &BspToken, tsc_hz: u64, usbio: &mut Option<io_boot::Storage>, a: Act) {
        bootlog::diag_note(format_args!("act: {a:?} (window kept)"));
        match a {
            Act::Screenshot => self.shot_save(t),
            Act::AudioRec => self.rec_audio_toggle(t, tsc_hz, usbio),
            Act::VidRec => self.rec_video_toggle(t, tsc_hz, usbio),
            _ => {}
        }
    }

    /// 창 안 대기 + 창이 받은 음량·무음·화면 저장·녹음·녹화 단축키를 바로 (창은 그대로)
    /// 저장한 공유기 자동 접속 한 걸음. 메인 고리와 창 뒤의 프레임이 같이 부른다 (메뉴를 열어 둬도 접속이 이어지게)
    fn wifi_auto_tick(&mut self, now_ms: u32) {
        self.wifi_auto.note_offs(io_boot::NetProxy::wifi_offs());
        // 상태를 쓰는 중에는 IO 코어가 네트워크 부름에 답하지 못함
        if self.wifi_hold || self.cur.net_wifi_on != Some(true) || shell::doneroute::bg_busy() {
            return;
        }
        // 부팅 때 IO 코어가 스스로 접속한 곳을 "쓰던 곳" 으로 (껐다 켤 때 바로 가기·안내 화면 이름) — 상태 사본만 읽음, 기다리지 않음
        if self.wifi_auto.picked().is_none()
            && let Some(s) = self.wifi_bg.as_ref().and_then(|p| p.wifi_status_now())
            && s.step == 4
            && let Ok(name) = core::str::from_utf8(&s.ssid[..usize::from(s.ssid_len).min(32)])
        {
            self.wifi_auto.adopt(name);
        }
        if let Some(p) = self.wifi_bg.as_mut() {
            self.wifi_auto.step(
                p,
                self.cur.net_ssid(),
                self.cur.net_pass(),
                &self.cur.net_saved,
                now_ms,
            );
        }
    }

    fn live_wait_mk(&mut self, l: &mut LiveLoc<'_, '_>, mk: &mut MenuKeys) {
        if let Some(a) = mk.keep_act.take() {
            if shell::keys::runs_in_place(a) {
                self.act_in_place(l.env.t, l.env.tsc_hz, l.usbio, a);
            } else {
                self.vol_act(a);
            }
        }
        self.live_wait(l);
        if core::mem::take(&mut mk.help) && mk.topic != shell::scrhelp::NONE {
            self.screen_help(l, mk);
        }
    }

    /// 윈도우+H: 지금 창 위에 그 화면의 설명을 띄운다 (MSX 는 계속 돈다). 닫으면 창 그림을 그대로 되돌림
    fn screen_help(&mut self, l: &mut LiveLoc<'_, '_>, mk: &mut MenuKeys) {
        let t = l.env.t;
        let (w, h) = (self.disp.mn.w, self.disp.mn.h);
        let n = (w * h) as usize;
        if self.disp.help_save.len() < n {
            let Some(b) = hal::uefi::alloc_u32(t, n, false) else {
                return;
            };
            self.disp.help_save = b;
        }
        self.disp.help_save[..n].copy_from_slice(&self.disp.back[..n]);
        let mut hv = shell::helpview::HelpView::screen(usize::from(mk.topic - 1));
        let sc = (h / 480).max(1);
        let mut redraw = true;
        loop {
            if core::mem::take(&mut redraw) | core::mem::take(&mut self.disp.live_redraw) {
                self.disp.paint(t, None, |cv| hv.draw(cv, &font::SMALL, sc));
            }
            let mut done = self.win_ptr().is_some_and(|p| p.press & 2 != 0);
            let (keys, nk) = mk.poll(t, l.usbio.as_mut());
            for k in keys.iter().take(nk).flatten() {
                redraw = true;
                done |= hv.key(*k);
            }
            if done || core::mem::take(&mut mk.help) || mk.hot_act.is_some() {
                break;
            }
            self.live_wait(l);
        }
        self.disp.back[..n].copy_from_slice(&self.disp.help_save[..n]);
        self.disp.blit(t, (0, 0, w, h));
        (self.disp.pop_last, self.disp.pop_tile) = (None, None);
        self.disp.live_redraw = true;
    }

    /// LAlt+↑+↓ 같이 (9.0.23 key_event 4.0.34): 음량은 먼저 누른 음량 키 앞으로, 무음은 그 앞 값의 반대로
    fn mute_undo(&mut self) {
        self.audio.mixer.master = self.menu.vol_undo;
        self.audio.mixer.master_mute = !self.menu.muted_undo;
        if self.audio.mixer.master_mute {
            self.disp.toast.f(S::MbMuted, format_args!(""));
        } else {
            self.disp
                .toast
                .f(S::MbVolPct, format_args!("{}", self.audio.mixer.master));
        }
    }

    /// 창을 메뉴 옆에 띄우기 시작: MSX 화면에 지금 메뉴를 새로 그려 메뉴 칸 그림을 적어 두고(창이 열린 동안 MSX 화면이 덮으면 되돌림), 창이 앉을 자리
    /// (마지막으로 열린 칸의 오른쪽 옆)를 정한다. 메모리가 없거나 너무 크면 옛 방식(메뉴를 닫고 창)
    fn behind_begin(
        &mut self,
        t: &BspToken,
        mb: &shell::menubar::MenuBar,
        mbi: &MbIn<'_>,
        sc: u32,
    ) {
        let (w, h) = (self.disp.mn.w, self.disp.mn.h);
        let env = self.mb_env(mbi);
        let pcs = mb.pieces(&font::SMALL, sc, w, h, &env);
        let mut b = Behind {
            rects: [(0, 0, 0, 0); 8],
            n: 0,
        };
        let mut total = 0usize;
        for r in &pcs.rects[..pcs.n] {
            let q = (r.x, r.y, r.x + r.w, r.y + r.h);
            total += ((q.2 - q.0) * (q.3 - q.1)) as usize;
            b.rects[b.n] = q;
            b.n += 1;
        }
        let cap = (w * h / 2) as usize;
        if b.n == 0 || total > cap {
            return;
        }
        if self.disp.behind_buf.is_none() {
            self.disp.behind_buf = filled_slice(t, cap, 0u32);
        }
        let Some(buf) = self.disp.behind_buf.as_deref_mut() else {
            return;
        };
        // 포인터 자국 없는 깨끗한 메뉴 그림을 만들어 적고, 화면에도 한 번 맞춰 올린다 (창 앞 마지막 전체 올림)
        self.disp.scr.invalidate();
        present_clean!(self.disp.scr, self.disp.back, self.m);
        {
            let mut cv = overlay::Canvas {
                buf: &mut self.disp.back[..(w * h) as usize],
                w,
                h,
                bgr: self.disp.scr.bgr,
            };
            mb.draw(&mut cv, &font::SMALL, sc, &env);
        }
        let mut off = 0usize;
        for &(x0, y0, x1, y1) in &b.rects[..b.n] {
            let rw = (x1 - x0) as usize;
            for y in y0..y1 {
                let src = (y * w + x0) as usize;
                buf[off..off + rw].copy_from_slice(&self.disp.back[src..src + rw]);
                off += rw;
            }
        }
        self.disp.blit_all(t);
        self.disp.live_dirty = None;
        shell::browse_ui::popup_anchor(Some(pcs.anchor));
        self.disp.behind = Some(b);
    }

    /// 메뉴 막대를 연다 (F10 = 9.0.23 menu_show: 직전 막대 칸·두 단계까지 되살림, 처음엔 막대만, 다시 여는 길은 닫을 때 그대로)
    fn menu_open(&mut self, reopen: Option<shell::menubar::MenuBar>, mbi: &MbIn<'_>) -> MenuRun {
        self.disp.behind_off(); // 창에서 메뉴로 돌아옴: 메뉴는 아래에서 새로 그린다 (그 사이 메뉴 값이 바뀌었을 수 있음)
        let mb = match reopen {
            Some(s) => s,
            None => {
                let mut b = self.menu.mem;
                b.show(&self.mb_env(mbi));
                b
            }
        };
        let mouse_on = self.hid.inp.st.set.count() > 0
            && self.hid.inp.st.mcfg.on
            && self.cur.mouse_menu != Some(false); // 마우스가 있으면 PC 포인터를 그림
        let _ = self.hid.inp.take_ptr();
        self.menu.corner = (0, false); // 메뉴가 닫힌 뒤 포인터가 구석에 있어도 바로 다시 열리지 않게
        MenuRun {
            mb,
            redraw: true,
            done: false,
            mouse_on,
            run: None,
        }
    }

    /// 메뉴 막대 한 프레임: 포인터·키를 받아 고르고, 바뀌었으면 그린다. 고르거나 닫으면 `mr.done`
    #[allow(clippy::too_many_arguments)]
    fn menu_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        mk: &mut MenuKeys,
        usbio: &mut Option<io_boot::Storage>,
        mbi: &MbIn<'_>,
        sc: u32,
        mr: &mut MenuRun,
    ) {
        mk.topic = shell::scrhelp::NONE;
        let mut mb = mr.mb;
        let mut redraw = mr.redraw;
        let mut done = mr.done;
        let mut run = mr.run;
        let mouse_on = mr.mouse_on;
        // 펼친 메뉴의 특수 카트리지 줄 가운데 아직 안 잰 종류의 롬 파일이 USB 에 있는지 잰다 (9.0.23 `sp_has_rom` — 그릴 때 처음 한 번)
        macro_rules! sp_probe {
            ($mb:expr) => {{
                let mut it = [shell::menubar::Item::Sep; shell::menubar::MAX_ITEMS];
                let mut changed = false;
                'probe: for &om in $mb.open_menus() {
                    let k = shell::menubar::items(om, &mut it);
                    for i in &it[..k] {
                        if let shell::menubar::Item::Act(_, Act::SpecialKind(_, kd)) = *i
                            && self.cs.sp_avail.get(usize::from(kd)) == Some(&0)
                        {
                            let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                                None => self.link.fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
                            };
                            // 한 번에 하나씩, 기다리지 않고 잰다: 답이 올 때까지 그 줄은 흐리지 않음
                            let found = match (msx_core::spcat::by_kind(i32::from(kd)), vol) {
                                (Some(sp), Some(v)) => self.cs.sp_probe.step(kd, sp, v, tsc_hz),
                                (Some(sp), None) => Some(!shell::cartctl::rom_listed(sp)), // USB 가 없으면 잴 수 없음: 롬이 필요 없는 것만 흐리지 않음 (9.0.23: read_file 이 없으면 흐림)
                                (None, _) => Some(true),
                            };
                            if let Some(ok) = found {
                                self.cs.sp_avail[usize::from(kd)] = if ok { 1 } else { -1 };
                                changed = true;
                            }
                            break 'probe;
                        }
                    }
                }
                changed
            }};
        }
        // 롬이 없어 흐린 특수 카트리지 줄을 골랐을 때: 메뉴는 그대로 두고 필요한 롬 파일(후보 둘까지)을 알림 (9.0.23 8.7.5 `sp_missing_toast`)
        macro_rules! sp_missing_note {
            ($a:expr) => {{
                if let Act::SpecialKind(_, kd) = $a
                    && let Some(sp) = msx_core::spcat::by_kind(i32::from(kd))
                {
                    let mut d = [0u8; 220];
                    let dn = shell::cartctl::missing_detail(sp, &mut d);
                    self.disp.toast.f(
                        S::MbSpMissingRom,
                        format_args!("{}", core::str::from_utf8(&d[..dn]).unwrap_or("")),
                    );
                    redraw = true;
                }
            }};
        }
        // PC 포인터: 마우스 이동 → 가리킨 줄 선택, 왼쪽 단추 = 고르기, 오른쪽 = 한 단계 뒤로, 휠 = ↑↓ (9.0.23 `mouse_frame` 의 메뉴 쪽)
        bootlog::run_beat(71); // 71~75 = 메뉴 한 바퀴의 구간 (느린 구간 기록): 71 마우스
        let (dx, dy, dz, b) = self.hid.inp.take_ptr();
        let press = b & !self.menu.ptr_btn;
        self.menu.ptr_btn = b;
        let before = mb;
        let moved = dx != 0 || dy != 0;
        if moved {
            let sens = self.hid.inp.st.mcfg.sens;
            self.menu.ptr_x =
                (self.menu.ptr_x + dx * sens * sc as i32 / 100).clamp(0, self.disp.mn.w as i32 - 1);
            self.menu.ptr_y =
                (self.menu.ptr_y + dy * sens * sc as i32 / 100).clamp(0, self.disp.mn.h as i32 - 1);
        }
        // 메뉴에서 고른 동작: 9.0.23 menu_key 의 keep 동작(음량·무음·속도 ±·삽입 후 리셋)은 메뉴를 둔 채 — 여기서는 동작 처리 뒤 다음 프레임에 같은 메뉴를 다시 연다.
        // 창을 여는 동작은 그 창을 Esc 로 닫으면 이 메뉴로 돌아온다 (snap)
        let mut pop_pick = false; // 메뉴 줄을 골라 끝났고 그 줄이 여는 창은 메뉴 옆에 뜬다
        macro_rules! mb_pick {
            ($a:expr) => {{
                let a = $a;
                run = Some(a);
                done = true;
                pop_pick = behind_popup_act(a);
                mb.remember();
                if matches!(a, Act::VolUp | Act::VolDown | Act::Mute | Act::SpeedUp | Act::SpeedDown | Act::ResetAfterInsert | Act::DiskResetAfter | Act::HdResetInsert | Act::HdResetEject | Act::VhdResetInsert) {
                    self.menu.back = Some(mb);
                } else {
                    self.menu.snap = Some(mb); // 창(속성·믹서 …)·도구 창(파일 관리자·네트워크 …)을 Esc 로 닫으면 이 메뉴로
                }
            }};
        }
        if moved || press != 0 || dz != 0 {
            // 휠 한 칸 = MouseWheel 줄 (15 까지, 9.0.23 menu_mouse — 대조 점검 42번). dz 양수 = 위
            let wheel = (-dz * self.hid.inp.st.mcfg.wheel.max(1)).clamp(-15, 15);
            match mb.mouse(
                self.menu.ptr_x,
                self.menu.ptr_y,
                press,
                wheel,
                &font::SMALL,
                sc,
                self.disp.mn.w,
                self.disp.mn.h,
                &self.mb_env(mbi),
            ) {
                shell::menubar::Ev::Act(a) => mb_pick!(a),
                shell::menubar::Ev::Close => done = true,
                shell::menubar::Ev::Missing(a) => sp_missing_note!(a),
                shell::menubar::Ev::None => {}
            }
            redraw |= mouse_on;
        }
        // 키: 9.0.23 key_event 처럼 단축키를 먼저 본다 (대조 점검 37번) — F10 = 닫기, 리셋 4종·끝내기 = 닫고 실행, F12 믹서 = 위에 열고 닫으면 이 메뉴로,
        // 메뉴를 둔 채 하는 동작(음량·무음·화면 저장·녹음·녹화·속도·일시 정지 …)은 실행 뒤 이 메뉴 그대로, 그 밖(창·파일 고르기)은 닫고 실행
        bootlog::run_beat(72); // 72 = 키 읽기·메뉴 이동
        let (evs, ne) = mk.poll_ev(t, usbio.as_mut());
        bootlog::run_beat(76); // 76 = 누른 키로 메뉴 옮기기
        for &(k, p) in &evs[..ne] {
            if done {
                break;
            }
            match self.hid.kb.ui_key(usize::from(k), p) {
                shell::keys::UiKey::Shortcut(Act::Menu) => done = true,
                shell::keys::UiKey::Shortcut(a) if shell::keys::runs_in_place(a) => {
                    self.act_in_place(t, tsc_hz, usbio, a);
                    redraw = true;
                }
                shell::keys::UiKey::Shortcut(a) => {
                    run = Some(a);
                    done = true;
                    if a == Act::PropsMix {
                        self.menu.snap = Some(mb);
                    } else if matches!(
                        a,
                        Act::VolUp
                            | Act::VolDown
                            | Act::Mute
                            | Act::SpeedNormal
                            | Act::SpeedUp
                            | Act::SpeedDown
                            | Act::SpeedMax
                            | Act::Speed2x
                            | Act::Speed4x
                            | Act::RunPause
                            | Act::IconsToggle
                            | Act::SprToggle
                            | Act::Stereo
                            | Act::ResetAfterInsert
                            | Act::DiskResetAfter
                            | Act::HdResetInsert
                            | Act::HdResetEject
                            | Act::VhdResetInsert
                            | Act::StateSave
                            | Act::QuickSave
                            | Act::QuickLoad
                            | Act::CartEject(_)
                            | Act::DiskEject(_)
                            | Act::DiskNext(_)
                            | Act::DiskWp(_)
                            | Act::TapeEject
                            | Act::TapeRewind
                            | Act::PrnOff
                            | Act::PrnText
                            | Act::PrnRaw
                            | Act::PrnEnd
                            | Act::PrnTear
                            | Act::PrnPop(_)
                    ) {
                        self.menu.back = Some(mb);
                    }
                }
                shell::keys::UiKey::MuteUndo => {
                    self.mute_undo();
                    redraw = true;
                }
                shell::keys::UiKey::Eaten => {}
                shell::keys::UiKey::None => {
                    if p && let Some(key) = shell::keys::menu_key_of(usize::from(k)) {
                        match mb.key(key, &self.mb_env(mbi)) {
                            shell::menubar::Ev::Act(a) => mb_pick!(a),
                            shell::menubar::Ev::Close => done = true,
                            shell::menubar::Ev::Missing(a) => sp_missing_note!(a),
                            shell::menubar::Ev::None => {}
                        }
                    }
                }
            }
        }
        if self.menu.slot_back.is_none() {
            mb.remember(); // 9.0.23 draw_menus: 펼친 단계를 기억 (다음 F10·메뉴마다 마지막 줄)
            self.menu.mem = mb;
        } else if !mb.dropped {
            done = true; // 슬롯 창에서 연 최근·특수 메뉴: Esc 한 번에 슬롯 창으로
        }
        if done && pop_pick && self.menu.slot_back.is_none() && mb.at.is_none() {
            self.behind_begin(t, &mb, mbi, sc); // 메뉴를 지우지 않고 그 옆에 창을 띄운다
        }
        mr.mb = mb;
        mr.redraw = redraw;
        mr.done = done;
        mr.run = run;
        // 옮겨 간 메뉴 자리 (멈춤이 어느 메뉴에서였는지 알려고, 시험판)
        if done {
            return;
        }
        bootlog::run_beat(73); // 73 = 특수 카트리지 롬 있는지 재기
        redraw |= sp_probe!(mb);
        bootlog::run_beat(74); // 74 = 메뉴 그리기
        redraw |= mb != before;
        if redraw || core::mem::take(&mut self.disp.live_redraw) {
            // 메뉴·포인터가 바뀌었으면 밑그림(MSX 화면)을 새로 깔고 전체를 올림, 기계가 돌아서 바뀐 것뿐이면 바뀐 곳과 메뉴만
            let full = core::mem::take(&mut redraw);
            if full {
                self.disp.scr.invalidate();
                present_clean!(self.disp.scr, self.disp.back, self.m);
                self.disp.live_dirty = None;
            }
            let env = self.mb_env(mbi);
            let mut cv = overlay::Canvas {
                buf: &mut self.disp.back[..(self.disp.mn.w * self.disp.mn.h) as usize],
                w: self.disp.mn.w,
                h: self.disp.mn.h,
                bgr: self.disp.scr.bgr,
            };
            let mut cover = mb.draw(&mut cv, &font::SMALL, sc, &env);
            if mouse_on && self.hid.inp.ptr_seen {
                cover = cover.union(shell::menubar::draw_pointer(
                    &mut cv,
                    self.menu.ptr_x as u32,
                    self.menu.ptr_y as u32,
                    sc,
                ));
            }
            if full {
                self.disp.blit_all(t);
            } else {
                self.disp
                    .blit_dirty(t, (cover.x, cover.y, cover.x + cover.w, cover.y + cover.h));
            }
        }
        mr.redraw = redraw;
        bootlog::run_beat(75); // 75 = 메뉴 한 바퀴 끝
    }
}

/// 속성 창(`Win::Props`)이 한 프레임씩 이어 가는 상태 — 구조조정 P4 5-A: 지역 변수 `win`·`pv`·`status`·`redraw`·`next`·`done` 을 묶음.
struct PropsRun {
    win: shell::propwin::PropWin,
    pv: shell::propwin::Props,
    status: &'static str,
    redraw: bool,
    /// "열기 >" 줄로 고른 창·동작
    next: Option<Act>,
    done: bool,
}

/// 소프트웨어 MIDI 음원·기계 구성·롬 읽기가 쥔 값 묶음 — 구조조정 P4 5-A: 지역 변수 `midi_synth`·`midi_assets`·`midi_test`·`placed`·`mt_scan`·`mt_scan_buf`·`sf_buf`·`sf_len`·
/// `midi_prog_t0`·`midi_prog_on` 을 묶음 (`App::midi`). 속성 창 MIDI 탭과 프레임마다의 롬 읽기(`App::midi_pump`)가 함께 씀.
struct MidiUi {
    /// 소프트웨어 MIDI 음원 방식 (9.0.23 MidiSynth: 0 끔 · 1 FM · 2 SoundFont · 3 MT-32/CM-32L · 4 SC-55)
    synth: u8,
    /// 읽어 오는 롬·SoundFont 와 읽기 진행자
    assets: shell::midiload::MidiLoad,
    /// 시험음(기계 번호·채널·음·끌 TSC)
    test: Option<(usize, u8, u8, u64)>,
    /// MIDI 기계 틀과 녹음기 — 아직 MIDI 단자가 없어 기계에 못 끼웠을 때 여기 있음
    placed: Option<(
        &'static mut msx_core::mididev::MidiBus,
        &'static mut msx_core::mididev::MidiRec,
    )>,
    /// 마지막으로 찾은 MT-32/CM-32L 롬 묶음(`shell::romsets`)과 그 제어 롬을 읽는 칸
    mt_scan: Option<shell::romsets::MtScan>,
    mt_scan_buf: Option<&'static mut [u8]>,
    /// 전면창의 음원 고르기 상자: 못 고르는 칸(롬 없음) 비트 — 처음 열 때 USB 를 한 번 보고 간직
    pick_dim: Option<u32>,
    /// 켤 때 물어 둔 롬 폴더의 답 — 롬 고르기 목록을 열 때 USB 를 다시 기다리지 않게 (2026-12-28)
    rom_memo: Option<shell::romsets::RomMemo<'static>>,
    /// 전면창에서 음원을 바꾸기 전의 기계 틀 (기계들, 개수, GS 기종, 바꾼 때의 TSC) — 전면창에서 고른 음원은 잠깐 쓰는 것이라
    /// 창을 닫거나 MSX 가 MIDI 를 내면 이것으로 되돌린다 (마스터님 2026-12-28: MSX 의 MIDI 는 MSX 쪽 음원으로 나야 함)
    front_orig: Option<FrontOrig>,
    /// MIDI 단자가 없는 기종에서 전면창이 떠 있는 동안만 기계 틀을 붙여 둠 (음원 고르기·파일 연주 — 2026-12-28)
    front_port: bool,
    /// 다른 기종으로 바꾸느라 빼 둔 GS 음원 (칸 번호 = `Sc55Set`)
    gs_cache: [Option<&'static mut dyn msx_core::gs::GsSynth>; 17],
    /// 떼어 둔 CM-32P (CM-64 로 고른 기계가 없을 때 — 다시 CM-64 를 고르면 롬을 다시 읽지 않고 붙임, 2026-12-28)
    cm_spare: Option<CarryCm>,
    /// 지금 고른 SoundFont 파일 이름 — MIDI 탭의 롬 · 음원 풀다운이 실행 중에 바꾼다 (읽는 곳은 `sf_name_of!`)
    sf_buf: [u8; settings::NAME_MAX],
    sf_len: usize,
    /// 롬·SoundFont 읽기 진행 안내: 읽기를 시작한 TSC(0 = 안 읽음)·띠를 올렸나
    prog_t0: u64,
    prog_on: bool,
    /// 마지막으로 올린 읽는 중 글 (이름, %) — 같은 기기에서 %가 뒤로 가지 않게, 글이 바뀔 때만 다시 올리게 (2026-12-13 점검 34번: 로그 수백 줄)
    prog_last: (&'static str, u8),
    /// MSX 가 멈춘 동안 MIDI 만 돈 프레임 수 — 믹서 창 계기는 (MSX 프레임 + 이것)이 바뀔 때마다 새로 그림 (멈춘 동안에도 계기가 소리를 따라가게)
    held_frames: u64,
    /// 지난 기종에서 넘겨받았지만 이번에 안 쓴 MIDI 음원 (다음 기종 바꾸기 때 다시 넘김)
    spare: MidiCarry,
    /// 전면창의 파일 연주 (전면창이 떠 있는 동안만)
    play: Option<FilePlay>,
    /// 연주 목록 (처음 고를 때 잡음 — 고르기 창이 빌려 감), 지금 곡 자리
    list: Option<shell::midilist::Playlist>,
    play_buf: Option<&'static mut [u8]>,
    /// 전면창이 MSX 를 멈춰 둠 — MSX 가 MIDI 를 내지 않을 때 전면창을 열면 (마스터님 2026-12-12). 그동안 MIDI 만 도는 프레임
    hold: bool,
    /// 전면창이 파일 고르기 창에 갔다 돌아오는 중 (멈춰 둔 MSX·연주를 그대로 이어감)
    reopen: bool,
    /// 전면창에서 마지막으로 고른 탭 (다시 열면 그 탭부터)
    front_sel: usize,
    /// JV-1080 전면창 CUTOFF·RESO 손잡이 값 (음원에 보낸 값과 같게 — 창을 다시 열어도 이어감)
    front_cc: [u8; 2],
    /// 파일 고르기로 가는 동안 간직한 전면창과 배율 — 고르기 창 뒤에 그대로 그리고, 돌아오면 그대로 다시 연다
    front_keep: Option<(shell::midifront::FrontWin<'static>, u32)>,
    /// Del 로 멈춘 곡 (기계 틀 칸, 목록 번호) — Del 을 한 번 더 누르면 그 곡을 처음부터 다시 (마스터님 2026-12-13)
    last_play: Option<(usize, usize)>,
}

impl App<'_> {
    /// 메뉴 막대(F10)·메뉴에서 고른 창·단축키로 연 창 11 곳(메뉴·속성·믹서·MIDI 믹서·입력·화면 효과·상태 저장/불러오기·키 편집·시스템 보기·About·Help)을 순서대로 돌린다.
    /// 옛 `main_loop` 한 바퀴 안의 창 블록(`choice == Some(Win::…)` 줄들)을 그대로 옮긴 것 — 호출 순서·`Mode` 바꿈·`live_wait` 자리 같음.
    /// `ur` = 이어지는 지역 값(고른 동작·창·메뉴로 돌아갈지·키·배율), `ui` = `App` 밖 지역 값 묶음.
    fn win_dispatch(
        &mut self,
        ui: &mut UiLoc<'_, '_, '_>,
        ur: &mut UiRunVals,
        uirun: UiRun,
        reopen: Option<shell::menubar::MenuBar>,
    ) {
        ur.mk.topic = shell::scrhelp::NONE;
        let (t, tsc_hz, name, par) = (
            ui.live.env.t,
            ui.live.env.tsc_hz,
            ui.live.env.name,
            ui.live.env.par,
        );
        // 메뉴 막대를 여는 종류 (새로 열기·되살리기)와 되살릴 메뉴 상태
        let in_menu = matches!(uirun, UiRun::Menu | UiRun::Reopen);
        // `App::diag_text` 에 넘길 `App` 밖 지역 값 (부를 때마다 빌려 만듦)
        macro_rules! diag_env {
            () => {
                DiagEnv {
                    tsc_hz,
                    t_start: ui.live.env.t_start,
                    name,
                    profile: &ui.spec.prof,
                    disk_write: ui.dg.disk_write,
                    ps2: ui.dg.ps2,
                    n_usb: ui.dg.n_usb,
                    mkbd: ui.dg.mkbd,
                    b2c: ui.dg.b2c,
                    key_layout: ui.dg.key_layout,
                    mm_w: ui.dg.mm_w,
                    mm_h: ui.dg.mm_h,
                    blt_us: ui.dg.blt_us,
                    copy_us: ui.dg.copy_us,
                    wc_pages: ui.dg.wc_pages,
                    scsi: ui.dg.scsi,
                    slot_exp: *ui.slot_exp,
                    st_log: &ui.st_log[..*ui.st_log_n],
                    media: &mut *ui.media,
                }
            };
        }
        self.misc.mode = if in_menu {
            self.misc.mode.in_menu()
        } else {
            self.misc.mode.in_window()
        };
        // F10 = 메뉴 막대(`shell::menubar`, 9.0.23 `m_file`·`m_run`·`m_options`·`m_tools`·`m_help`): 키·마우스(PC 포인터)로 고른다.
        // §8-25: 열려 있는 동안에도 기계·소리는 계속 돌고(`live_wait`), 창이 떠 있으면 키는 창만 받는다(MSX 키 행렬은 열 때·닫을 때 모두 놓음).
        // 단축키로 창을 바로 여는 동작(F12 믹서 등)은 막대 없이 아래 창 블록으로.
        if reopen.is_none() {
            self.hid
                .kb
                .release_all(&self.hid.remap, &mut self.hid.kbd16); // 다시 여는 길은 눌린 수식 키(LAlt+↑ 되풀이 등)를 그대로 둠
        }
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        if in_menu {
            // `App::mb_env` 에 넘길 `App` 밖 지역 값 (부를 때마다 빌려 만듦)
            macro_rules! mb_in {
                () => {
                    MbIn {
                        len: ui.live.env.len,
                        hard: ui.media.hard(),
                        hd2: ui.hd2_cur.as_str(),
                        ini: ui.ini,
                        tape_port: ui.tape_port,
                        name: ui.live.env.name,
                        turbo_r: ui.live.env.turbo_r,
                    }
                };
            }
            shell::camwin::set_present(io_boot::camera::present());
            let mut mr = self.menu_open(reopen, &mb_in!());
            self.menu.pad_start = false;
            loop {
                self.menu_step(
                    t,
                    tsc_hz,
                    &mut ur.mk,
                    &mut *ui.live.usbio,
                    &mb_in!(),
                    ur.sc,
                    &mut mr,
                );
                // 패드 Start = 메뉴 열기·닫기 (9.0.23 `update_joystick`)
                if mr.done || core::mem::take(&mut self.menu.pad_start) {
                    break;
                }
                self.live_wait_mk(&mut ui.live, &mut ur.mk);
            }
            ur.run = mr.run;
            ur.choice = ur.run.and_then(Win::of_act);
        }
        if ur.choice.is_none() {
            ur.win_back = false;
        }
        let win_opened = ur.choice.is_some();
        // 창이 떠 있는 동안 단축키를 창보다 먼저 (9.0.23 `key_event`): F10 = 모두 닫고 메뉴, 그 밖 = 창을 닫고 그 일, 끝나면 이 창으로
        let mut opened = ur.run;
        ur.mk.arm(self.hid.kb.shortcuts, shell::keys::HotMode::All);
        if ur.choice == Some(Win::Props) {
            // 속성 창 (3차 A `shell::propwin`, 9.0.23 `open_props`): 에뮬레이션·비디오·효과·소리·출력 장치·MIDI·입력·네트워크 탭.
            // 바꾸면 곧바로 기계·믹서·설정에 넣는다(저장은 자동). "열기 >" 줄은 이 창을 닫고 그 창(믹서·입력 장치·네트워크·기종 고르기)을 연다
            let tab = ur
                .run
                .and_then(shell::propwin::Tab::of_act)
                .unwrap_or(shell::propwin::Tab::Emu);
            let mut pr = self.props_open(t, par, tab, ui.vid_outs, *ui.video, &*ui.live.usbio);
            while !pr.done && ur.mk.hot_act.is_none() {
                self.props_step(
                    t,
                    tsc_hz,
                    &mut *ui.pers,
                    &mut ur.mk,
                    &mut *ui.live.usbio,
                    &mut *ui.live.set_scratch,
                    &ui.spec.prof,
                    ui.native_sub,
                    ur.sc,
                    name,
                    &mut *ui.video,
                    &mut pr,
                );
                self.live_wait_mk(&mut ui.live, &mut ur.mk);
            }
            self.cur.video = ui.video.to_cfg(self.disp.icons.always);
            let (pv, next) = (&pr.pv, pr.next);
            // 슬롯 확장을 바꾼 채 나감 (9.0.23 `PQ_EXPAND`): 에뮬레이터를 다시 시작할까요? 예 = 슬롯을 바꾸고 꽂힌 롬을 모두 뺌, 아니오 = 슬롯 구성 그대로
            let (now, want, keep) = (
                self.cur.slot_expand.unwrap_or(0),
                pv.slot_expand,
                pv.slot_keep,
            );
            // RESET 단추 (마스터님 2026-12-16, 스위치와 따로): 누른 슬롯(비트 꺼짐)은 확장 카트리지 안의 카트리지를 모두 뺀다 —
            // 확장 중이면 꽂힌 것을 빼고(SRAM 먼저 저장), 꺼져 있으면 기억해 둔 것을 지움
            let units = expand_units(&ui.spec.prof);
            for (k, unit) in units.iter().enumerate() {
                if keep >> k & 1 != 0 {
                    continue;
                }
                if now >> k & 1 != 0
                    && let Some(unit) = *unit
                {
                    for n in 0..msx::CART_SLOTS {
                        if self.m.dev.slots.carts[n].as_ref().is_some_and(|c| c.slot == unit) {
                            self.sram_save_slot(tsc_hz, name, ui.live.usbio, n);
                            self.cs.specials.eject(&mut self.m, n);
                            self.cs.sram_rom[n].1 = 0;
                            self.cs.sram_special[n] = false;
                        }
                    }
                }
                self.cur.exp.clear(k);
            }
            self.cur.exp.keep = 3; // OFF 는 늘 "안의 것은 그대로"
            if want != now
                && self.ask_window(&mut ui.live, shell::askwin::Kind::Expand, 0)
                    == shell::askwin::Answer::Yes(0)
            {
                self.expand_apply(ui, t, tsc_hz, name, want);
            }
            // "열기 >" 로 고른 창·동작: 창이면 아래 창 블록이, 아니면 동작 처리가 받는다
            if next.is_some() && next.and_then(Win::of_act).is_none() {
                ur.win_back = false; // 창이 아닌 동작 (그 동작이 끝나면 메뉴는 닫힌 채)
            }
            ur.run = next;
            if ur.mk.hot_act.is_none() {
                opened = next; // "열기 >" 로 고른 창이 이제 돌아올 창
            }
            // 기종 줄의 Enter(·←→)로 연 기종 고르기: 속성 창 기종 칸 바로 아래에 팝업으로 뜨고(속성 창은 뒤에 그대로), 고르지 않고 닫으면 속성 창으로 돌아온다
            self.menu.props_back = ur.mk.hot_act.is_none()
                && matches!(next, Some(Act::MachineSel | Act::MachineStep(_)));
            if self.menu.props_back && next == Some(Act::MachineSel) {
                self.menu.props_hold = Some((pr.win, pr.pv));
            }
            ur.choice = next
                .and_then(Win::of_act)
                ; // MIDI 기기가 없어도 전면창은 열린다 (거기서 음원을 고름 — 마스터님 2026-12-28)
            self.misc.mode = if ur.choice.is_some() {
                self.misc.mode.in_window()
            } else {
                self.misc.mode.leave_ui()
            }; // 메뉴를 닫고 창으로, 창이 아니면 기계 방식으로
            if ur.choice.is_none() {
                self.disp.scr.invalidate();
                self.disp.live_dirty = None;
            }
        }
        // 위 속성 창이 "열기 >" 로 고른 창까지 포함해, 지금 열 창 하나를 여기서 한 곳에서 고른다 (창 안의 대기 고리 `live_wait` 는 각 창 안에 그대로)
        match ur.choice {
            Some(Win::Mixer) => {
                // 믹서 창: 바꾸면 곧바로 기계·출력에 넣는다(닫은 뒤 첫 프레임부터 들림). "설정 저장" = 지금 설정 통째로(옵트인, 넘겨받은 USB 에만)
                let mut mx = self.mixer_open(t, true);
                while !mx.done && ur.mk.hot_act.is_none() {
                    self.mixer_step(
                        t,
                        tsc_hz,
                        &mut *ui.pers,
                        &mut ur.mk,
                        ui.live.usbio.as_mut(),
                        ur.sc,
                        &mut mx,
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
            }
            Some(Win::LineMix) => {
                // 세부 믹서: 칩의 소리 줄마다 음량·끄기 (설정에 저장)·혼자 듣기 (저장 안 함). 닫으면 파형 모으기를 끔
                let mut lm = self.linemix_open(t);
                while !lm.done && ur.mk.hot_act.is_none() {
                    self.linemix_step(t, &mut ur.mk, ui.live.usbio.as_mut(), ur.sc, &mut lm);
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
                self.m.dev.line_watch(None);
            }
            Some(Win::MidiMix) => {
                // MIDI 믹서 창 (U-15, 9.0.23 `fe_midimix.inc` 창 19): 기계마다 음량·좌우·끄기·받는 채널. 값은 기계에 바로 (MSX 는 계속 돈다).
                // 키는 세트 1 스캔 코드 그대로(9.0.23 `midimix_key`). S = 설정 저장 (지금 설정 통째로)
                let mut mmr = self.midimix_open(t, par, &mut *ui.midi_mix);
                while !mmr.done && ur.mk.hot_act.is_none() {
                    self.midimix_step(
                        t,
                        tsc_hz,
                        &mut *ui.pers,
                        &mut ur.mk,
                        ui.live.usbio.as_mut(),
                        ur.sc,
                        &mut *ui.midi_mix,
                        &mut mmr,
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
            }
            Some(Win::Input) => {
                // 입력 장치 창 (9.0.23 속성 창 조이스틱·마우스 탭): 조이스틱 포트·키, 마우스·터치패드 사용/비사용·감도·뒤집기·MSX 포트. 바꾸면 곧바로 쓰인다.
                // 키보드 조이스틱 키는 Enter 로 고른 뒤 누르는 PC 키로 바꾼다. "설정 저장" = 지금 설정 통째로(옵트인, 넘겨받은 USB 에만)
                let mut inr = self.input_open(t);
                while !inr.done && ur.mk.hot_act.is_none() {
                    self.input_step(
                        t,
                        &mut ur.mk,
                        ui.live.usbio.as_mut(),
                        ur.sc,
                        &mut inr,
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
                self.hid.inp.store(&mut self.cur.input); // 다른 저장 창(믹서 등)에서 저장해도 바꾼 입력 설정이 함께 나가게
                self.cur.mouse_port = Some(self.hid.inp.st.mouse_port);
            }
            Some(Win::Camera) => {
                // 카메라 창: 열려 있는 동안만 카메라가 돈다. 받기·색 바꾸기는 IO 코어, MSX 는 계속 돈다
                let mut cam = self.camera_open(t);
                while !cam.done && ur.mk.hot_act.is_none() {
                    self.camera_step(t, &mut ur.mk, ui.live.usbio.as_mut(), ur.sc, &mut cam);
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
                self.camera_close(&cam);
            }
            Some(Win::StateLoad) => {
                ur.mk.topic = shell::scrhelp::STATE;
                // 상태 불러오기 창 (9.0.23 `open_state_list`): `States` 의 .sta 를 새것부터. 고르는 동안 기계는 계속 돌고, 목록·파일을 읽는 순간만 멈춘다(`blocking`).
                self.state_wait(&mut ui.live); // 앞의 상태 저장이 아직 쓰는 중이면 끝난 뒤에 (MSX 는 돌며)
                if ui.st_buf.is_none() {
                    *ui.st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                        .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                }
                let mut list: Option<shell::stfile::StList> = None;
                let vsel: Option<&mut dyn usbmenu::Vol> = match ui.live.usbio.as_mut() {
                    Some(s) => Some(s as &mut dyn usbmenu::Vol),
                    None => self
                        .link
                        .fwv
                        .as_deref_mut()
                        .map(|f| f as &mut dyn usbmenu::Vol),
                };
                match (vsel, ui.st_buf.as_mut()) {
                    (None, _) => self.disp.toast.f(S::MbNoUsb, format_args!("")),
                    (_, None) => self.disp.toast.f(S::NoMemory, format_args!("")),
                    (Some(st), Some((_, scratch))) => {
                        blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
                            // 걸린 하드·플로피 일을 먼저 끝낸다(같은 완료 큐 — F9 와 같음)
                            if let Some(s) = st.storage() {
                                usbmenu::finish_all(
                                    s,
                                    &mut self.m.dev.media.fdc.drv,
                                    self.link.hard.as_mut(),
                                    self.link.disk_sync.as_mut(),
                                    tsc_hz,
                                );
                            }
                            list = Some(state_list(st, tsc_hz, scratch));
                        })
                    }
                }
                let mut load: Option<shell::stfile::Path> = None;
                if let Some(list) = list.as_ref() {
                    self.win_open(t);
                    self.disp.live_dirty = None;
                    let mut pick = shell::statewin::StPick::default();
                    let mut redraw = true;
                    let mut done = false;
                    while !done && ur.mk.hot_act.is_none() {
                        if redraw || core::mem::take(&mut self.disp.live_redraw) {
                            redraw = false;
                            let texts = shell::statewin::Texts {
                                title: tr(S::St9List),
                                none: tr(S::St9None),
                                keys: tr(S::St9Keys),
                            };
                            let ptr = self.menu.wptr.then_some((
                                self.menu.ptr_x as u32,
                                self.menu.ptr_y as u32,
                                ur.sc,
                            ));
                            self.disp.paint(t, ptr, |cv| {
                                pick.draw(cv, &font::SMALL, ur.sc, list, &texts)
                            });
                        }
                        let (keys, nk) = ur.mk.poll(t, ui.live.usbio.as_mut());
                        // 키 다음에 마우스를 같은 길로 (`Ok` = 키, `Err` = 마우스)
                        let mouse = self.win_ptr();
                        redraw |= mouse.is_some();
                        for input in keys
                            .iter()
                            .take(nk)
                            .flatten()
                            .map(|k| Ok(*k))
                            .chain(mouse.map(Err))
                        {
                            let n = list.items().len();
                            let ev = match input {
                                Ok(k) => pick.key(k, n),
                                Err(p) => pick.mouse(&p, n),
                            };
                            match ev {
                                shell::statewin::Ev::Moved => redraw = true,
                                shell::statewin::Ev::Load(i) => {
                                    load = list
                                        .items()
                                        .get(i)
                                        .map(|e| shell::stfile::Path::new(e.name()));
                                    ur.win_back = false; // 9.0.23 state_list_key: 고르면 dialog_done (메뉴로 안 돌아감)
                                    done = true;
                                }
                                shell::statewin::Ev::Back => done = true,
                                shell::statewin::Ev::None => {}
                            }
                            if done {
                                break;
                            }
                        }
                        self.live_wait_mk(&mut ui.live, &mut ur.mk);
                    }
                }
                if load.is_some() {
                    self.st_load = load; // 메인 고리가 읽어 불러온다
                }
                self.disp.live_dirty = None;
            }
            Some(Win::KeyEdit) => {
                // 키 편집기(S2e-2, 9.0.23 fe_keyed.inc 를 목록으로): 맨 위 = 설정 저장 · 모두 기본으로, 그 아래 MSX 키 88 개.
                // Enter = 그 MSX 키로 쓸 PC 키를 누름, Left = 이 MSX 키로 바꾼 PC 키를 기본으로. 바꾸면 곧바로 키보드에 넣는다.
                let kname = ui.live.env.name;
                let kera = mach_gen(
                    kname,
                    ui.live.env.turbo_r,
                    self.m.dev.video.vdp.v9958,
                    self.m.dev.video.vdp.v9938,
                );
                let mut ke = self.keyed_open(t, kname, kera);
                while !ke.done && ur.mk.hot_act.is_none() {
                    self.keyed_step(
                        t,
                        tsc_hz,
                        &mut *ui.pers,
                        &mut ur.mk,
                        ui.live.usbio.as_mut(),
                        ur.sc,
                        &mut ke,
                        kname,
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
            }
            Some(Win::ScEdit) => {
                // 단축키 편집기 (9.0.23 `fe_tools.inc` 대화 창 8): 동작마다 단축키를 정함. 바꾸면 곧바로 쓰이고 설정·`Keyboard Config\X86MSX.shortcuts` 에 자동 저장
                let mut se = self.sced_open(t);
                while !se.done && ur.mk.hot_act.is_none() {
                    self.sced_step(t, &mut ur.mk, ui.live.usbio.as_mut(), ur.sc, &mut se);
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
            }
            Some(Win::SysView) => {
                // 시스템 보기(S2e-1): 진단 글을 줄 목록으로. 시험판은 첫 줄 = 진단 저장(DIAG.TXT — 사용자가 고른 저장, 옵트인). 제품판은 보기만.
                let n = self.diag_text(&mut diag_env!(), ui.live.usbio.as_ref(), &mut *ui.diag_buf);
                let mut sv = self.sys_open(t, &ui.diag_buf[..n]);
                while !sv.done && ur.mk.hot_act.is_none() {
                    let (sname, slen) = (ui.live.env.name, ui.live.env.len);
                    self.sys_step(
                        t,
                        tsc_hz,
                        &mut ur.mk,
                        &mut ui.live.env,
                        ui.live.usbio,
                        ur.sc,
                        &mut sv,
                        sname,
                        slen,
                        (ui.tape_port, msx::expand_state(&ui.spec.prof)),
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
                // 전면창에서 왔는데 다른 단축키로 나감(전면창으로 돌아가지 않음): 간직한 전면창·연주를 놓고 MSX 를 다시 돌린다
                if self.midi.reopen && ur.mk.hot_act.is_some_and(|h| h != Act::MidiFront) {
                    self.front_abandon(t);
                }
            }
            Some(Win::About) => {
                ur.mk.topic = shell::scrhelp::NONE;
                // X86MSX R 에 대하여 (D 묶음 U-18, 9.0.23 A_ABOUT → draw_info(1)): ↑↓ 두 줄, ←→ 쪽, Esc·Enter 닫기
                if ui.about_mem.is_none() {
                    let blank = shell::helpview::WLine {
                        kind: shell::helpview::Kind::Blank,
                        a: 0,
                        b: 0,
                    };
                    *ui.about_mem = hal::uefi::alloc_pages(t, shell::aboutwin::TEXT_MAX, false)
                        .zip(filled_slice(t, shell::aboutwin::LINES_MAX, blank));
                }
                if let Some((abuf, alines)) = ui.about_mem.as_mut() {
                    let pc = shell::aboutwin::PcInfo {
                        machine: name,
                        scr_w: self.disp.mn.w,
                        scr_h: self.disp.mn.h,
                        video: "",
                        sound: self.sd.status,
                    };
                    let an = shell::aboutwin::build(abuf, &pc);
                    let mut av = shell::aboutwin::AboutView::new(
                        core::str::from_utf8(&abuf[..an]).unwrap_or(""),
                        alines,
                    );
                    self.win_open(t);
                    let mut redraw = true;
                    let mut done = false;
                    while !done && ur.mk.hot_act.is_none() {
                        done = self.win_step(
                            t,
                            &mut ur.mk,
                            ui.live.usbio.as_mut(),
                            &mut av,
                            ur.sc,
                            &mut redraw,
                        );
                        self.live_wait_mk(&mut ui.live, &mut ur.mk);
                    }
                }
            }
            Some(Win::MidiFront) => {
                ur.mk.topic = shell::scrhelp::FRONT;
                // MIDI 전면창 (F1 뼈대): 꽂힌 음원마다 탭. MSX 상태는 읽지도 바꾸지도 않고 키만 받는다 (MSX 는 계속 돈다)
                // 파일 고르기에서 돌아옴: 간직한 전면창을 그대로 (그 사이 MSX 멈춤·연주도 그대로)
                let mut first = true;
                let mut hold_mouse = false; // 음원을 골라 창을 새로 만들었다: 아직 누르고 있는 마우스 단추를 새 누름으로 받지 않게
                loop {
                let mut again = false; // 음원을 바꿨다: 창을 새 음원으로 다시 만든다
                let reopen = core::mem::take(&mut self.midi.reopen);
                let kept = self.midi.front_keep.take();
                let mut fw = match kept {
                    Some((fw, _)) if reopen => fw,
                    other => {
                        if let Some((old, _)) = other {
                            self.front_give_back(old);
                        }
                        // MSX 가 MIDI 를 내지 않고 있으면(2 초 넘게 안 보냄) 전면창이 떠 있는 동안 MSX 를 멈춘다 (마스터님 2026-12-12)
                        let at = self.audio.midi_sent_at;
                        self.midi.hold = at == 0 || hal::time::tsc().saturating_sub(at) > 2 * tsc_hz;
                        self.front_port_begin(t);
                        let sound = self.dev_sounds();
                        let (buf, pic) = self.front_pics(t, tsc_hz, ui.live.usbio.as_mut(), sound);
                        let mut fw = shell::midifront::FrontWin::with_pics(sound, self.midi.front_sel, buf, pic);
                        fw.set_cc(self.midi.front_cc);
                        let (cache, done) = self.front_cache(t, ur.sc.max(1));
                        fw.set_cache(cache, done);
                        if core::mem::take(&mut hold_mouse) {
                            fw.hold_mouse();
                        }
                        fw
                    }
                };
                if fw.is_empty() {
                    fw.ask_pick(); // 기기가 하나도 없으면 바로 음원 고르기
                }
                fw.home(); // F9 로 열든 고르기 창에서 돌아오든 커서는 음량 다이얼부터 (마스터님 2026-12-13)
                // 전면창이 떠 있는 동안 상태 아이콘은 안 보임 (마스터님 2026-12-13) — 여백을 다시 칠해 그려 둔 것도 지운다
                self.disp.icons.hide = true;
                self.disp.scr.invalidate_margins();
                if core::mem::take(&mut first) {
                    self.win_open(t);
                }
                let mut redraw = true;
                let mut done = false;
                let mut gain_dirty = false;
                let mut gain_rep: Option<(bool, u64)> = None; // LAlt+↑↓ 길게 누름: (올림, 다음에 바꿀 TSC)
                let mut btn_to = shell::midifront::btn_target(fw.cur_kind());
                let mut io = shell::midifront::IoAct::default();
                while !done {
                    // Esc 로 닫을 때까지 메뉴 단축키는 받지 않는다. 믹서(F12)·MIDI 믹서 단축키만: 전면창·연주는 그대로 두고 그 위에 띄우며, 닫으면 전면창으로 (마스터님 2026-12-13)
                    match ur.mk.hot_act {
                        Some(a @ (Act::PropsMix | Act::MidiMix)) => {
                            ur.mk.hot_act = None;
                            self.front_mixer(t, tsc_hz, par, ui, ur, &mut fw, a);
                            redraw = true;
                            continue;
                        }
                        // 시스템 보기: 파일 고르기처럼 전면창·연주를 간직해 두고 그 창으로 (닫으면 `menu.ret` 로 전면창이 그대로 다시 열림 — 마스터님 2026-12-13)
                        Some(Act::SysView | Act::Diag) => {
                            self.midi.reopen = true;
                            break;
                        }
                        Some(_) => ur.mk.hot_act = None,
                        None => {}
                    }
                    // 음원 없는 기계(USB OUT·녹음기)의 채널 불·MIDI 불 (기계 틀의 셈만 읽음)
                    if let Some(b) = self.m.dev.ext.synth.midibus.as_deref() {
                        for (i, d) in b.dev.iter().enumerate().take(b.n.min(shell::midifront::MAX)) {
                            io.step(i, &d.ch_on, d.bytes);
                        }
                    }
                    let usb_ok = ui.live.usbio.as_ref().is_some_and(|u| u.has_midi());
                    let rec_len = self.audio.midi_out.rec.as_deref().map_or(0, |r| r.len());
                    // GAIN 손잡이: 기기 음량(MIDI 믹서와 같은 값)을 프레임마다 비춰 준다 — 다른 곳에서 바뀌어도 따라가게
                    if let Some(b) = self.m.dev.ext.synth.midibus.as_deref() {
                        let mut v = [100u8; shell::midifront::MAX];
                        for (i, x) in v.iter_mut().enumerate().take(b.n) {
                            *x = b.dev[i].vol;
                        }
                        redraw |= fw.set_vols(v);
                    }
                    // 코어가 내주는 값은 프레임 사이(일꾼이 끝난 뒤)에 읽기만 한다
                    // 음원이 일꾼에 가 있으면(MSX 보호: 기다리지 않고 맡김) 끝난 판의 사본을 본다 — gs_view. 창이 열려 있는 동안만 사본을 만든다
                    self.m.dev.midi_mirror(true);
                    let gv = self.m.dev.gs_view();
                    // GS 롬 음원(SC-55 계열·SC-88 계열·SC-8850·SC-8820)은 모두 같은 `sc55` 자리의 객체 — 탭 종류는 `dev_sounds` 가 그 모델 이름으로 정했다
                    let gm_name = self.front_gm_name();
                    // 롬·SoundFont 를 읽는 중인 기계: 윗줄에 읽는 중 % (소리가 아직 없으니 다른 값은 없음)
                    let loading = if self.m.dev.ext.synth.midi_wait { self.midi.assets.progress().map(|(_, p)| p) } else { None };
                    let engs = self.m.dev.ext.synth.midi_dev_eng;
                    redraw |= fw.set_live(|i, k| {
                        use shell::midimix::DevSound as D;
                        if let Some(p) = loading
                            && engs.get(i).is_some_and(|e| *e == msx::MidiEngine::None)
                            && !matches!(k, D::UsbOut | D::MidRec)
                        {
                            return shell::midifront::Live {
                                text: Some((shell::midifront::text20(format_args!("LOADING  {p:3}%")), [0; 16])),
                                ..shell::midifront::Live::NONE
                            };
                        }
                        match (k, gv.ready.then_some(&gv)) {
                            (
                                D::Sc55 | D::Sc55Mk1 | D::Sc88 | D::Sc88Pro | D::Sc8850 | D::Sc8820 | D::Sc880 | D::Sk88Pro | D::VeGsPro | D::Xpgs
                                | D::Sc155 | D::Sc55St | D::ScB55 | D::Scc1a,
                                Some(s),
                            ) => {
                                // 복사만: 글자 20 + 점 그림, 목소리 수, 점 화면(한 점 한 비트 1280 바이트)
                                let gfx = s.bits.map(|(bits, (w, h))| (w, h, bits));
                                shell::midifront::Live { text: s.panel, voices: s.voices, gfx, ..shell::midifront::Live::NONE }
                            }
                            // JV-1080: 글자 LCD 2 줄 × 40 (펌웨어가 쓴 그대로)·목소리 수
                            (D::Jv1080 | D::Xv3080, Some(s)) => shell::midifront::Live { clcd: s.clcd, voices: s.voices, ..shell::midifront::Live::NONE },
                            // MV-30: 240×64 점 화면 (바뀐 횟수와 함께 — 바뀌지 않으면 창도 다시 안 그림)·목소리 수
                            (D::Mv30, Some(s)) => shell::midifront::Live { wide: s.wide, voices: s.voices, ..shell::midifront::Live::NONE },
                            // MT-32·CM-64(Munt): 단추 흉내가 바꾸는 LCD 20 글자 (점 그림 없음)·쓰고 있는 부분음 수
                            (D::Mt32 | D::Cm64 | D::Cm32l, _) => shell::midifront::Live {
                                text: gv.mt_lcd.map(|t| (t, [0; 16])),
                                voices: gv.mt_voices,
                                gfx: None,
                                meter: gv.mt_meter.map(|(l, led)| {
                                    let mut a = [0u8; 16];
                                    a[..9].copy_from_slice(&l);
                                    (a, 9, led)
                                }),
                                lamp: None,
                                clcd: None,
                                wide: None,
                            },
                            // GM(우리 음원): 윗줄 이름·목소리 수·채널 16 막대 (표시등 = 울리는 목소리가 있나 — GM 은 MIDI 받음 표시가 따로 없음)
                            (D::Fm | D::Sf2, _) => {
                                let g = gv.gm.get(i).copied().flatten();
                                shell::midifront::Live {
                                    text: Some((if k == D::Sf2 { gm_name[i] } else { *b"GM FM  16 PART      " }, [0; 16])),
                                    voices: g.map(|(v, _)| v),
                                    gfx: None,
                                    meter: g.map(|(v, l)| (l, 16, v > 0)),
                                    lamp: None,
                                    clcd: None,
                                    wide: None,
                                }
                            }
                            // 음원 없는 기계: 윗줄 상태, 채널 16 불, 둘째 불 = USB 장치 있음 / 녹음 중
                            (D::UsbOut | D::MidRec, _) => {
                                let rec = k == D::MidRec;
                                let text = if rec {
                                    if rec_len > 0 { shell::midifront::text20(format_args!("REC   {rec_len} B")) } else { shell::midifront::text20(format_args!("REC  STBY")) }
                                } else if usb_ok {
                                    shell::midifront::text20(format_args!("USB OUT  connected"))
                                } else {
                                    shell::midifront::text20(format_args!("USB OUT  not found"))
                                };
                                shell::midifront::Live {
                                    text: Some((text, [0; 16])),
                                    voices: None,
                                    gfx: None,
                                    meter: Some((io.act.get(i).copied().unwrap_or([0; 16]), 16, io.led(i))),
                                    lamp: Some(if rec { rec_len > 0 } else { usb_ok }),
                                    clcd: None,
                                    wide: None,
                                }
                            }
                            _ => shell::midifront::Live::NONE,
                        }
                    });
                    // 전면판 그림 늘리기: 프레임마다 약 2 ms 만큼만 (PC 가 느리면 더 여러 프레임에 — 다 만든 줄부터 보임)
                    let (p0, budget) = (hal::time::tsc(), tsc_hz / 500);
                    while fw.prep(8) {
                        redraw = true;
                        if hal::time::tsc() - p0 >= budget {
                            break;
                        }
                    }
                    // 파일 연주: 곡 이름·시간을 보이고, Ins·FILE = 고르기 창(돌아오면 다시 열림), Del·멈춤 = 멈춤
                    let mut label: shell::toolwin::Txt<96> = shell::toolwin::Txt::new();
                    let play = self.midi.play.as_ref().map(|p| {
                        // 목록의 몇 번째 곡인지 앞에 ("3/10 곡이름")
                        if let (Some(i), Some(l)) = (p.idx, self.midi.list.as_ref()) {
                            let _ = core::fmt::Write::write_fmt(&mut label, format_args!("{}/{} ", i + 1, l.len()));
                            // 곡 종류 (GS·XG·GM … — 목록에 넣을 때 정해 둔 것, 마스터님 2026-12-13)
                            if let Some(t) = l.kind(i).filter(|t| !matches!(t, shell::miditype::MidiType::Plain | shell::miditype::MidiType::Bad)) {
                                let _ = core::fmt::Write::write_fmt(&mut label, format_args!("[{}] ", t.label()));
                            }
                        }
                        label.push(core::str::from_utf8(&p.name[..p.name_len]).unwrap_or(""));
                        (p.dev, label.as_str(), (p.smf.played() / u64::from(msx_types::SAMPLE_RATE_HZ)) as u32)
                    });
                    redraw |= fw.set_play(play);
                    done = self.win_step(t, &mut ur.mk, ui.live.usbio.as_mut(), &mut fw, ur.sc, &mut redraw);
                    // LAlt+↑↓ (전체 음량 단축키): 전면창에서도 전체 음량을 바꾸고 아래에 음량판을 띄운다 (`vol_act`).
                    // 창에서는 USB 키의 자동 반복이 없으므로 길게 누르면 0.4 초 뒤부터 1/16 초마다 되풀이한다 (마스터님 2026-12-13)
                    let now = hal::time::tsc();
                    let turn_to = if let Some(a @ (Act::VolUp | Act::VolDown)) = ur.mk.keep_act {
                        ur.mk.keep_act = None;
                        gain_rep = Some((a == Act::VolUp, now + tsc_hz * 2 / 5));
                        Some(a == Act::VolUp)
                    } else if let Some((up, at)) = gain_rep {
                        if !ur.mk.hot_held() {
                            gain_rep = None;
                            None
                        } else if now >= at {
                            gain_rep = Some((up, now + tsc_hz / 16));
                            Some(up)
                        } else {
                            None
                        }
                    } else {
                        None
                    };
                    if let Some(up) = turn_to {
                        self.vol_act(if up { Act::VolUp } else { Act::VolDown });
                    }
                    // 음원 고르기 (Home): 상자를 열 때 USB 에 롬이 있는 기종을 한 번 알아 두고, 고르면 꽂는다 (롬은 꽂힌 뒤 저절로 읽힘)
                    if fw.pick_ask_step() {
                        // MSX 가 MIDI 를 내는 중(2 초 안)에는 바꾸지 않는다: 바꿔도 곧 되돌려지고, 그 사이 롬을 다시 읽느라 게임 음악이 끊긴다 (2026-12-28)
                        let at = self.audio.midi_sent_at;
                        if at != 0 && hal::time::tsc().saturating_sub(at) <= 2 * tsc_hz {
                            self.disp.toast.f(S::MidiPickBusy, format_args!(""));
                        } else {
                            // 롬이 있는 기종은 부팅 때 살펴 둔 것을 쓴다 (그때 못 찾았으면 지금 한 번 더). SoundFont 는 고른 이름이 있나만 본다
                            if self.midi.pick_dim.is_none() {
                                self.front_pick_scan(t, tsc_hz, &mut *ui.live.usbio, &mut *ui.live.set_scratch, false);
                            }
                            let mut dim = self.midi.pick_dim.unwrap_or(0);
                            if sf_name_of!(self.midi).is_empty() {
                                let at = shell::midifront::PICK.iter().position(|p| *p == Some(shell::midifront::PickSyn::Kind(msx_core::mididev::MDK_GM, 0)));
                                dim |= at.map_or(0, |i| 1 << i);
                            }
                            fw.open_pick(dim);
                        }
                        redraw = true;
                    }
                    if let Some(what) = fw.pick_step() {
                        if self.front_pick_apply(t, fw.cur_dev(), what) {
                            (again, done, hold_mouse) = (true, true, true); // 저장하지 않는다: 잠깐 쓰는 음원
                        }
                        redraw = true;
                    }
                    // MSX 가 MIDI 를 내기 시작했다: 잠깐 바꿔 쓴 음원을 MSX 쪽 설정으로 되돌린다
                    if self.midi.front_orig.as_ref().is_some_and(|o| self.audio.midi_sent_at > o.at) && self.front_pick_restore(t) {
                        (again, done) = (true, true);
                    }
                    let (want_file, want_stop) = fw.file_step();
                    // Del: 연주 중이면 멈춤, 멈춰 있으면 Del 로 멈춘 곡을 처음부터 다시 (마스터님 2026-12-13)
                    if want_stop {
                        if let Some(p) = self.midi.play.as_ref() {
                            self.midi.last_play = p.idx.map(|i| (p.dev, i));
                            self.file_play_stop();
                        } else if let Some((dev, i)) = self.midi.last_play.take()
                            && self.midi.list.as_ref().is_some_and(|l| i < l.len())
                        {
                            self.file_play_start(dev, i);
                        }
                        redraw = true;
                    }
                    // PgUp·PgDn: 연주 목록의 이전·다음 곡 (끝·처음에서 돌아감). 연주 중이면 그 기기로, 아니면 지금 탭의 기기로 (멈춘 뒤엔 목록 첫 곡·끝 곡부터)
                    let skip = fw.skip_step();
                    if skip != 0
                        && let Some(n) = self.midi.list.as_ref().map(|l| l.len()).filter(|&n| n > 0)
                        && let Some(dev) = self.midi.play.as_ref().map(|p| p.dev).or_else(|| fw.cur_dev())
                    {
                        let cur = self.midi.play.as_ref().and_then(|p| p.idx);
                        let next = match (cur, skip > 0) {
                            (Some(i), true) => (i + 1) % n,
                            (Some(i), false) => (i + n - 1) % n,
                            (None, true) => 0,
                            (None, false) => n - 1,
                        };
                        self.file_play_start(dev, next);
                        redraw = true;
                    }
                    if want_file && let Some(d) = fw.cur_dev() {
                        (self.want.media, self.want.midi_file) = (true, Some(d));
                        (self.menu.front_back, self.midi.reopen) = (true, true);
                        done = true;
                    }
                    // 눌린 단추 판이 바뀌었으면 합성기 앞 대기열에 넣는다 (음원은 다음 프레임 맨 앞에서 받음 — 창은 음원을 직접 만지지 않는다)
                    // 받는 곳은 탭 음원에 따라 GS 롬 음원 또는 MT-32. 받는 곳이 바뀌면 앞 곳은 모두 뗀다
                    let to = shell::midifront::btn_target(fw.cur_kind());
                    if to != btn_to {
                        self.front_send(btn_to, 0);
                        btn_to = to;
                    }
                    if let Some(mask) = fw.buttons_step() {
                        self.front_send(to, mask);
                        redraw = true;
                    }
                    // GAIN 을 돌렸으면 기기 음량에 넣는다 (소리를 만든 뒤 곱하는 값 — 음원 합성은 그대로). 올리면 MIDI 믹서처럼 음소거를 푼다
                    if let Some((d, v)) = fw.gain_step() {
                        if let Some(b) = self.m.dev.ext.synth.midibus.as_deref_mut().filter(|b| d < b.n) {
                            if v > b.dev[d].vol {
                                b.dev[d].mute = false;
                            }
                            b.dev[d].vol = v;
                            gain_dirty = true;
                        }
                        redraw = true;
                    }
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
                // GAIN 을 돌렸으면 닫을 때 한 번 저장 (돌릴 때마다 USB 에 쓰면 느려서 — MIDI 믹서와 같음)
                if gain_dirty && self.midi.front_orig.is_none() {
                    let _ = self.midi_save(t, tsc_hz, ui.live.usbio.as_mut(), &mut *ui.pers);
                }
                // 닫을 때 눌린 단추는 모두 뗀다
                if let Some(mask) = fw.release_all() {
                    self.front_send(btn_to, mask);
                }
                self.m.dev.midi_mirror(false); // 창이 닫혔으니 사본은 그만 만든다
                self.disp.icons.hide = false; // 상태 아이콘 다시 (다시 그릴 때)
                self.disp.scr.invalidate_margins();
                self.midi.front_sel = fw.sel();
                self.midi.front_cc = fw.cc();
                // 정말 닫음(파일 고르기로 가는 것이 아님): 곡을 멈추고 MSX 를 다시 돌린다 (전면창이 있을 때만 연주 — 마스터님 2026-12-12)
                if !self.midi.reopen {
                    self.file_play_stop();
                    self.midi.hold = false;
                    if !again {
                        self.front_pick_restore(t); // 닫으면 MSX 쪽 음원으로
                        self.front_port_end();
                    }
                }
                if self.midi.reopen {
                    self.midi.front_keep = Some((fw, ur.sc.max(1))); // 파일 고르기 창 뒤에 그대로 보이고, 돌아오면 다시 연다
                } else {
                    self.front_give_back(fw);
                }
                if !again {
                    break;
                }
                }
            }
            Some(Win::Help) => {
                ur.mk.topic = shell::scrhelp::NONE;
                // 도움말(S2e-4, 9.0.23 fe_sys.inc draw_help): ↑↓ 주제, ←→ 넘기기, Esc 닫기
                let mut hv = shell::helpview::HelpView::new();
                self.win_open(t);
                let mut redraw = true;
                let mut done = false;
                while !done && ur.mk.hot_act.is_none() {
                    done = self.win_step(
                        t,
                        &mut ur.mk,
                        ui.live.usbio.as_mut(),
                        &mut hv,
                        ur.sc,
                        &mut redraw,
                    );
                    self.live_wait_mk(&mut ui.live, &mut ur.mk);
                }
            }
            Some(Win::Props) | None => {} // 속성 창은 위에서 이미 돌았다 (거기서 "열기 >" 로 바뀐 창이 이 match 가 받는 창)
        }
        self.disp.scr.invalidate(); // 메뉴를 지우고 MSX 화면 전체를 다시 올린다
        (self.disp.pop_tile, self.disp.pop_toast) = (None, None);
        self.disp.live_dirty = None;
        self.disp.live_redraw = false;
        if self.menu.back.is_none() {
            self.hid
                .kb
                .release_all(&self.hid.remap, &mut self.hid.kbd16); // 창이 떠 있는 동안 놓친 뗌 신호 — 눌린 키 없이 시작 (keep 동작 뒤 메뉴를 다시 열 길은 수식 키를 그대로)
        }
        self.m.dev.io.kbd.copy_from_slice(&self.hid.kbd16[..11]);
        // 믹서 단축키(F12)는 믹서 → 세부 믹서 → 닫힘 으로 돈다 (돌아갈 창·메뉴 없음)
        if ur.mk.hot_act == Some(Act::PropsMix)
            && let Some(next) = ur.choice.and_then(shell::win::mixer_key_next)
        {
            ur.mk.hot_act = None;
            self.menu.hot = next;
            (self.menu.ret, self.menu.ret_snap, self.menu.snap, self.menu.slot_menu) = (None, None, None, None);
            if next.is_some() {
                ur.run = None;
                return;
            }
        }
        // 창이 단축키를 받았으면 다음 프레임에 그 일 (이 창을 연 단축키면 Esc 처럼 닫기만)
        if self.menu.hot_from(&mut ur.mk, opened, false) && self.menu.hot.is_some() {
            ur.run = None;
            return;
        }
        // 메뉴에서 연 창을 Esc·닫기로 나왔으면 다음 프레임에 그 메뉴로 (9.0.23 dialog_back 의 snap_valid — 대조 점검 39번)
        if ur.win_back
            && win_opened
            && let Some(s) = self.menu.snap.take()
        {
            self.menu.back = Some(s);
        }
    }
}

impl App<'_> {
    /// 꽂힌 MIDI 기계의 종류 (빈 자리 = 0)
    fn midi_kinds(&mut self) -> [u8; msx_core::mididev::MIDI_DEV_MAX] {
        let mut k = [0u8; msx_core::mididev::MIDI_DEV_MAX];
        if let Some(b) = midi_bus_of!(self) {
            for (i, d) in b.devs().iter().enumerate() {
                k[i] = d.kind;
            }
        }
        k
    }
    /// 속성 창 MIDI 탭이 보일 값을 지금 기계 상태로 채운다 (꽂힌 기계·받는 채널·단자·롬 줄 글)
    fn midi_props(&mut self, pv: &mut shell::propwin::Props, usbio: &Option<io_boot::Storage>) {
        pv.midi_devs = self.midi_kinds();
        self.m.dev.midi_jacks_prune(); // 뺀 카트리지·바뀐 기종의 꺼 둠 표시는 지움
        pv.midi_jacks = (msx::midi_jacks(&self.m.dev) & 7) as u8;
        pv.midi_hw = self.m.dev.io.midi.hw; // GT 내장 표준 인터페이스 (기종이 GT 일 때만)
        pv.midi_pack = self.m.dev.io.midi.pack; // X86 MIDI 를 꽂았을 때 인터페이스팩
        pv.midi_jack_on = (0..3u8).fold(0, |a, j| a | u8::from(self.m.dev.midi_jack_on(j)) << j);
        pv.fx = self.cur.midi_fx();
        pv.midi_in = self.cur.midi_in == Some(true);
        pv.midi_in_port = self.cur.midi_in_port.unwrap_or(0);
        let usb_midi = usbio.as_ref().is_some_and(|u| u.has_midi());
        pv.midi_in_dev = usb_midi;
        pv.midi_bad = 0;
        pv.midi_workers = shell::midiguard::workers_of(self.m.dev.ext.fork.0) as u8;
        pv.midi_gs_set = self.cur.sc55_set.unwrap_or(0);
        // 줄 오른쪽의 짧은 상태 (9.0.23 `mt_short_status`)
        let engs = self.m.dev.ext.synth.midi_dev_eng;
        // 음원이 일꾼 코어에 가 있으면 여기서는 비어 보인다 — 그때는 쓰는 엔진과 사본(`gs_view`)으로 안다 (2026-12-28: "FM 으로"·"롬 없음" 으로 잘못 나왔음)
        let gv_sf2 = self.m.dev.gs_view().sf2;
        let st_in = (
            engs.contains(&msx::MidiEngine::Mt32)
                || self
                    .m
                    .dev
                    .ext
                    .synth
                    .mt32
                    .as_deref()
                    .is_some_and(|s| s.is_open()),
            engs.contains(&msx::MidiEngine::Sc55)
                || self
                    .m
                    .dev
                    .ext
                    .synth
                    .sc55
                    .as_deref()
                    .is_some_and(|s| s.ready()),
            self.midi.assets.active(),
            gv_sf2 != 0
                || self
                    .m
                    .dev
                    .ext
                    .synth
                    .gm
                    .as_deref()
                    .is_some_and(|g| g.sf2_presets(0) > 0),
            usbio.is_none() && self.link.fwv.is_none(),
        );
        let mut bad = 0u8;
        if let Some(b) = midi_bus_of!(self) {
            for (i, d) in b.devs().iter().enumerate() {
                pv.midi_rx[i] = d.rx_mask;
                pv.midi_port[i] = d.port;
                (
                    pv.midi_opt[i],
                    pv.midi_vol[i],
                    pv.midi_pan[i],
                    pv.midi_lvl[i],
                ) = (d.opt, d.vol, d.pan, d.lvl);
                pv.midi_mute = (pv.midi_mute & !(1 << i)) | (u8::from(d.mute) << i);
                let mut tx = shell::propwin::Txt::<96>::new();
                shell::romsets::rom_text(
                    self.midi.mt_scan.as_ref(),
                    d.kind,
                    d.opt,
                    (
                        sf_name_of!(self.midi),
                        self.cur.gs_sound_font().unwrap_or(""),
                    ),
                    self.cur.mt_rom(),
                    self.cur.sc55_set.unwrap_or(0),
                    &mut tx,
                );
                pv.midi_rom[i].set(tx.as_str());
                let si = shell::midistat::In {
                    kind: d.kind,
                    opt: d.opt,
                    mute: d.mute,
                    eng: engs[i],
                    mt_open: st_in.0,
                    sc_ready: st_in.1,
                    loading: st_in.2,
                    sf_ok: st_in.3,
                    usb_ok: usb_midi,
                    usb_bad: st_in.4,
                };
                pv.midi_lv[i] = shell::midistat::short(&si, &mut pv.midi_stat[i]);
                if pv.midi_lv[i] == shell::midistat::Level::Bad {
                    bad += 1;
                }
            }
        }
        pv.midi_bad = bad;
    }
    /// 시험음을 끈다 (끝나는 때·기계를 빼거나 순서를 바꿀 때): 울리던 음에 Note Off
    fn midi_test_stop(&mut self) {
        if let Some((i, ch, note, _)) = self.midi.test.take() {
            let _ = self.m.dev.midi_dev_send(i, &[0x80 | ch, note, 0]);
        }
    }
    /// MIDI 단자가 생겼으면 기계 틀을 기계에 끼운다 (X86 MIDI 자동 꽂기·빼기는 마스터님 결정으로 없앰).
    /// 부르는 때: MIDI 탭에서 기계 구성을 바꾼 뒤(`quiet` = 거짓 — 알림), 상태를 불러온 뒤(9.0.23 `resume_load` — 조용히)
    fn midi_attach(&mut self) {
        midi_attach_of!(self);
    }
    /// 9.0.23 `midi_ui_from_bus`: 기계 구성을 설정 줄에 옮기고, 틀 없는 음원 방식(`midi.synth`)은 첫 기계를 따른다
    /// 이 PC 의 코어로 `kind`(GS 면 기종 `set`)를 `i` 자리에(`None` = 새로) 꽂으면 못 돌리나 — 못 돌리면 까닭을 알리고 참 ([`shell::midiguard`], 2026-12-12)
    fn midi_blocked(&mut self, i: Option<usize>, kind: u8, set: u8, name: &str, status: &mut &'static str) -> bool {
        let w = shell::midiguard::workers_of(self.m.dev.ext.fork.0);
        let Some(b) = midi_bus_of!(self).and_then(|bus| shell::midiguard::check_bus(bus, w, set, i, kind, 0)) else {
            return false;
        };
        self.disp.toast.f(b.text(), format_args!("{name}"));
        *status = tr(b.text());
        true
    }
    /// `except` 자리 말고 GS 롬 기계(GS, 설정 0)가 이미 꽂혀 있나 — GS 롬 음원 자리는 하나뿐이라 둘째는 소리가 FM 으로 떨어지고,
    /// 둘째의 기종을 바꾸면 첫째의 음원까지 바뀐다 (2026-12-28: 둘째 GS 롬 기계는 막음, GS SoundFont 는 됨)
    fn gs_rom_other(&mut self, except: Option<usize>) -> bool {
        midi_bus_of!(self).is_some_and(|b| {
            b.devs().iter().enumerate().any(|(j, d)| Some(j) != except && d.kind == msx_core::mididev::MDK_GS && d.opt == 0)
        })
    }
    /// `except` 자리 말고 MT-32 계열이 이미 꽂혀 있나 — 음원 자리가 하나라 둘째는 FM 으로 난다 (2026-12-28)
    fn mt_other(&mut self, except: Option<usize>) -> bool {
        midi_bus_of!(self).is_some_and(|b| {
            b.devs().iter().enumerate().any(|(j, d)| Some(j) != except && d.kind == msx_core::mididev::MDK_MT32)
        })
    }
    fn mt_refuse(&mut self, status: &mut &'static str) {
        self.disp.toast.f(S::MidiOneMt, format_args!(""));
        *status = tr(S::MidiOneMt);
    }
    /// 꽂혀 있던 GS 음원(`set` 기종)을 버리지 않고 둔다 — 펌웨어 메모리는 돌려받지 못하므로 버리면 다시 고를 때마다 새로 잡혔다 (2026-12-28)
    fn gs_stash(&mut self, set: u8) {
        self.m.dev.midi_home(); // 음원이 일꾼에 가 있으면 먼저 되찾음
        if let Some(e) = self.m.dev.ext.synth.sc55.take() {
            for ch in 0..16u8 {
                for b in [0xB0 | ch, 120, 0] {
                    e.midi(b); // 울리던 소리는 다시 꽂을 때 먼저 끔
                }
            }
            if let Some(slot) = self.midi.gs_cache.get_mut(usize::from(set)) {
                *slot = Some(e);
            }
        }
    }
    /// 둘째 GS 롬 기계를 막았다고 알린다
    fn gs_rom_refuse(&mut self, status: &mut &'static str) {
        self.disp.toast.f(S::MidiOneGs, format_args!(""));
        *status = tr(S::MidiOneGs);
    }
    /// 전면창 고르기 상자의 흐린 칸(롬 없는 기종)을 USB 에서 살펴 `midi.pick_dim` 에 둔다. USB 를 기다리며 읽으므로 MSX 가 돌기 전(부팅)에 부른다
    /// (2026-12-28: 전에는 Home 을 처음 누를 때 읽어 그 순간 소리가 끊길 수 있었음). 롬을 하나도 못 찾았으면 기억하지 않는다 (다음에 다시 살핌)
    /// `boot` = MSX 가 돌기 전: 물은 답을 `midi.rom_memo` 에 적어 두고 MT-32 롬 묶음도 알아 둔다 (설정 창의 롬 목록이 그것을 씀)
    fn front_pick_scan(&mut self, t: &BspToken, tsc_hz: u64, usbio: &mut Option<io_boot::Storage>, scratch: &mut Option<&'static mut [u8]>, boot: bool) {
        let mut memo_new = if boot { hal::uefi::alloc_pages(t, 16 << 10, false).map(shell::romsets::RomMemo::new) } else { None };
        let mut memo_off = shell::romsets::RomMemo::new(&mut []);
        if boot && self.midi.mt_scan_buf.is_none() {
            self.midi.mt_scan_buf = hal::uefi::alloc_pages(t, shell::romsets::CTL_MAX, false);
        }
        let scan_buf = if boot { self.midi.mt_scan_buf.as_deref_mut() } else { None };
        let mut scan = None;
        let found = with_rom_io!(self.link.fwv, t, tsc_hz, usbio, scratch, |live| {
            use msx_core::mididev::MDK_MT32;
            use shell::midifront::{PICK, PickSyn};
            use shell::romsets::RomIo as _;
            let mut io = shell::romsets::MemoRec { io: &mut live, memo: memo_new.as_mut().unwrap_or(&mut memo_off) };
            if let Some(buf) = scan_buf {
                scan = Some(shell::romsets::MtScan::scan(&mut io, buf));
            }
            io.sf_files(&mut |_| {});
            let pk = shell::romsets::build_pick(&mut io, None, 0, msx_core::mididev::MDK_GS, 0, ("", ""), ("", ""), 0);
            let mut have = 0u32; // 비트 n = GS 기종 n 의 롬이 있음
            for it in &pk.items[..pk.n] {
                if let shell::propwin::PickAct::Sc55Set(n) = it.act
                    && it.ok
                {
                    have |= 1 << n;
                }
            }
            // MT-32 계열: 소리 롬 크기로 가른다 (MT-32 = 512 KiB, CM-32L = 1 MiB). CM-64 는 CM-32L 롬 + CM-32P 롬 네 개
            let (mut files, mut mt, mut cl, mut cm) = (0usize, false, false, 0u8);
            shell::romsets::RomIo::mt32_files(&mut io, &mut |name, size| {
                files += 1;
                match shell::midiload::CM32P_FILES.iter().position(|f| f.eq_ignore_ascii_case(name)) {
                    Some(i) => cm |= 1 << i,
                    None if size == 512 << 10 => mt = true,
                    None if size == 1 << 20 => cl = true,
                    None => {}
                }
            });
            let mut dim = 0u32;
            for (i, p) in PICK.iter().enumerate() {
                let ok = match p {
                    Some(PickSyn::Gs(n)) => have >> n & 1 != 0,
                    Some(PickSyn::Kind(MDK_MT32, 0)) => mt && files >= 2,
                    Some(PickSyn::Kind(MDK_MT32, 2)) => cl && cm == 0x0F,
                    Some(PickSyn::Kind(MDK_MT32, _)) => cl && files >= 2,
                    _ => true,
                };
                dim |= u32::from(!ok) << i;
            }
            (dim, have != 0 || files != 0)
        });
        if let Some((dim, true)) = found {
            self.midi.pick_dim = Some(dim);
        }
        if found.is_some() && boot {
            self.midi.mt_scan = scan;
            self.midi.rom_memo = memo_new.filter(|m| !m.full);
        }
    }
    /// 설정 파일을 쓰는 동안만: 전면창에서 잠깐 바꿔 쓴 음원 대신 MSX 쪽 MIDI 설정을 `cur` 에 넣어 둔다 (두 번 부르면 제자리 — 쓰기 앞뒤로 한 번씩)
    fn front_swap(&mut self) {
        if let Some(o) = self.midi.front_orig.as_mut() {
            core::mem::swap(&mut self.cur.midi, &mut o.cfg);
            core::mem::swap(&mut self.cur.sc55_set, &mut o.set);
            core::mem::swap(&mut self.cur.midi_synth, &mut o.cur_synth);
        }
    }
    /// 끝내기·기종 바꾸기 앞: 잠깐 바꿔 쓴 음원을 버리고 설정과 기계 틀만 MSX 쪽으로 (롬은 다시 읽지 않음 — 곧 끝남).
    /// 잠깐 쓴 음원 객체는 고르기와 달라 닫는다 (다음 기종으로 넘기지 않게)
    fn front_pick_forget(&mut self) {
        let Some(o) = self.midi.front_orig.take() else { return };
        self.m.dev.midi_home();
        if self.cur.sc55_set.unwrap_or(0) != o.set.unwrap_or(0)
            && let Some(e) = self.m.dev.ext.synth.sc55.take()
        {
            e.close();
        }
        if self.cur.midi.mt_model() != o.cfg.mt_model()
            && let Some(e) = self.m.dev.ext.synth.mt32.take()
        {
            e.close();
        }
        if let Some(b) = midi_bus_of!(self) {
            while b.n > 0 {
                b.unplug(b.n - 1);
            }
            for d in o.dev.iter().take(o.n) {
                // 설정 값만 옮긴다 — 간직해 둔 사본의 실행 상태(채널 불·수준·받던 SysEx 조각)는 옛것이라 쓰지 않음 (2026-12-28)
                if let Some(j) = b.plug(d.kind, d.opt) {
                    let n = &mut b.dev[j];
                    (n.opt, n.vol, n.pan, n.mute, n.rx_mask, n.port) = (d.opt, d.vol, d.pan, d.mute, d.rx_mask, d.port);
                }
            }
        }
        (self.cur.midi, self.cur.sc55_set, self.cur.midi_synth, self.midi.synth) = (o.cfg, o.set, o.cur_synth, o.synth);
    }
    /// 전면창에서 잠깐 바꿔 쓴 음원을 MSX 쪽 설정으로 되돌린다. 되돌렸으면 `true`
    fn front_pick_restore(&mut self, t: &BspToken) -> bool {
        let Some(mut o) = self.midi.front_orig.take() else { return false };
        self.midi_test_stop();
        self.file_play_stop();
        let was = self.cur.sc55_set;
        if let Some(b) = midi_bus_of!(self) {
            // 바꿔 끼우지 않은 자리에서 그 사이 바꾼 음량·좌우·끄기·채널·단자는 살린다 (GAIN·MIDI 믹서)
            for i in 0..o.n.min(b.n) {
                let (now, old) = (&b.dev[i], &mut o.dev[i]);
                if o.touched >> i & 1 == 0 && (now.kind, now.opt) == (old.kind, old.opt) {
                    (old.vol, old.pan, old.mute, old.rx_mask, old.port) = (now.vol, now.pan, now.mute, now.rx_mask, now.port);
                }
            }
            while b.n > 0 {
                b.unplug(b.n - 1);
            }
            for d in o.dev.iter().take(o.n) {
                // 설정 값만 옮긴다 — 간직해 둔 사본의 실행 상태(채널 불·수준·받던 SysEx 조각)는 옛것이라 쓰지 않음 (2026-12-28)
                if let Some(j) = b.plug(d.kind, d.opt) {
                    let n = &mut b.dev[j];
                    (n.opt, n.vol, n.pan, n.mute, n.rx_mask, n.port) = (d.opt, d.vol, d.pan, d.mute, d.rx_mask, d.port);
                }
            }
        }
        // 설정 줄·기종별 기록·음원 방식도 바꾸기 전 것으로 (잠깐 쓴 음원이 기록에 남지 않게) — 아래 `midi_follow` 가 살린 값을 다시 적는다
        (self.cur.midi, self.cur.sc55_set, self.cur.midi_synth, self.midi.synth) = (o.cfg, o.set, o.cur_synth, o.synth);
        self.m.dev.midi_home(); // 음원이 일꾼에 가 있으면 먼저 되찾음
        if was.unwrap_or(0) != o.set.unwrap_or(0) {
            self.gs_stash(was.unwrap_or(0));
        }
        self.midi_follow();
        self.midi_refresh(t);
        true
    }
    /// 전면창의 음원 고르기: 기계 틀의 `slot` 자리(없으면 새 자리)를 고른 음원으로 바꾼다. 바뀌었으면 `true` (롬은 그 뒤 저절로 읽힘)
    fn front_pick_apply(&mut self, t: &BspToken, slot: Option<usize>, what: shell::midifront::PickSyn) -> bool {
        use msx_core::mididev::{MDK_GS, MDK_MT32, MIDI_DEV_MAX};
        use shell::midifront::PickSyn;
        let name = shell::midifront::pick_name(what);
        let cur_set = self.cur.sc55_set.unwrap_or(0);
        let (kind, opt, set) = match what {
            PickSyn::Unplug => (0, 0, cur_set),
            PickSyn::Gs(set) => (MDK_GS, 0, set),
            PickSyn::Kind(kind, opt) => (kind, opt, cur_set),
        };
        // 아무것도 안 바뀌는 경우는 먼저 거른다 (간직하기 전에 — 2026-12-28: 거부됐는데도 "잠깐 쓰는 중" 으로 남았음)
        let n = midi_bus_of!(self).map_or(0, |b| b.n);
        let slot = slot.filter(|&i| i < n);
        if what == PickSyn::Unplug {
            if slot.is_none() {
                return false;
            }
        } else {
            if slot.is_none() && n >= MIDI_DEV_MAX {
                self.disp.toast.f(S::MidiFull, format_args!(""));
                return false;
            }
            let mut status = "";
            if self.midi_blocked(slot, kind, set, name, &mut status) {
                return false;
            }
            if matches!(what, PickSyn::Gs(_)) && self.gs_rom_other(slot) {
                self.gs_rom_refuse(&mut status);
                return false;
            }
            if kind == MDK_MT32 && self.mt_other(slot) {
                self.mt_refuse(&mut status);
                return false;
            }
        }
        // 처음 바꿀 때 MSX 쪽 설정을 간직해 둔다 (창을 닫거나 MSX 가 MIDI 를 내면 되돌림)
        if self.midi.front_orig.is_none() {
            let (set, synth, cur_synth, cfg) = (self.cur.sc55_set, self.midi.synth, self.cur.midi_synth, self.cur.midi);
            self.midi.front_orig = midi_bus_of!(self).map(|b| FrontOrig { dev: b.dev.clone(), n: b.n, set, synth, cur_synth, cfg, at: 0, touched: 0 });
        }
        if let Some(o) = self.midi.front_orig.as_mut() {
            o.at = hal::time::tsc();
            // 빼면 뒤 자리가 밀리므로 모두 바뀐 것으로 친다
            o.touched |= match (what, slot) {
                (PickSyn::Unplug, _) => 0xFF,
                (_, Some(i)) => 1 << i,
                (_, None) => 0,
            };
        }
        self.midi_test_stop();
        self.file_play_stop();
        if what == PickSyn::Unplug {
            let i = slot.unwrap_or(0);
            let kind = self.midi_kinds()[i];
            if let Some(b) = midi_bus_of!(self) {
                b.unplug(i);
            }
            self.midi_follow();
            self.disp.toast.f(S::MidiUnplugged, format_args!("{}", msx_core::mididev::class(kind).name));
            self.midi_refresh(t);
            return true;
        }
        let plugged = midi_bus_of!(self).and_then(|b| {
            if let Some(i) = slot {
                b.unplug(i);
            }
            let j = b.plug(kind, opt)?;
            b.dev[j].opt = opt; // 기종 기록은 (종류, 설정)으로 찾으므로 되살리기 앞에 넣는다
            if kind == MDK_MT32 {
                b.dev[j].rx_mask = if opt == 2 { 0xFFFE } else { 0x03FE }; // 실기 기본 2~10, CM-64 는 PCM 쪽 11~16 까지
            }
            self.cur.midi.recall(&mut b.dev[j], set);
            // 새 기계는 끝에 꽂히므로 원래 자리로 옮긴다 (탭 차례가 그대로이게)
            if let Some(i) = slot {
                for k in (i..j).rev() {
                    b.swap(k, k + 1);
                }
            }
            Some(j)
        });
        if plugged.is_none() {
            self.disp.toast.f(S::MidiFull, format_args!(""));
            self.midi_follow();
            self.midi_refresh(t);
            return slot.is_some(); // 뺀 것은 뺀 것이니 창은 다시 만든다
        }
        if let PickSyn::Gs(set) = what {
            self.cur.sc55_set = Some(set);
            if cur_set != set {
                self.gs_stash(cur_set);
            }
        }
        self.midi_follow();
        self.disp.toast.f(S::MidiPlugged, format_args!("{name}"));
        self.midi_refresh(t);
        true
    }
    /// 전면창 파일 연주 시작: 연주 목록의 `idx` 번째 곡을 지금 곡 자리에 복사해 기계 틀 칸 `dev` 로. 못 풀면 알림만
    fn file_play_start(&mut self, dev: usize, idx: usize) {
        self.file_play_stop();
        let (Some(list), Some(buf)) = (self.midi.list.as_ref(), self.midi.play_buf.as_deref_mut()) else { return };
        let (data, base) = (list.data(idx), list.name(idx));
        let len = data.len().min(buf.len());
        buf[..len].copy_from_slice(&data[..len]);
        match msx_core::smf::SmfPlay::new(&buf[..len]) {
            Ok(smf) => {
                let mut name = [0u8; 64];
                let mut n = base.len().min(name.len());
                while !base.is_char_boundary(n) {
                    n -= 1;
                }
                name[..n].copy_from_slice(&base.as_bytes()[..n]);
                // 기기 이름도 (2026-12-13: 실기 로그의 "device 1" 이 JV-1080 이 아니라 GM SoundFont 였음 — 어느 음원이 연주했는지 바로 보이게)
                let kind = shell::midifront::tab_name(self.dev_sounds().get(dev).copied().unwrap_or(shell::midimix::DevSound::None));
                bootlog::diag_note(format_args!("midi file: play {} \"{base}\" ({len} B) on device {} ({kind})", idx + 1, dev + 1));
                use shell::midimix::DevSound as D;
                let mt32 = matches!(self.dev_sounds().get(dev), Some(D::Mt32 | D::Cm64 | D::Cm32l));
                let mut ev = [(0u8, 0u32); 16];
                let mut k = 0;
                msx_core::smf::song_reset(mt32, &mut |m| {
                    for &b in m {
                        ev[k] = (b, 0);
                        k += 1;
                    }
                });
                self.m.dev.midi_dev_feed(dev, &ev[..k]);
                self.midi.play = Some(FilePlay { dev, smf, len, idx: Some(idx), name, name_len: n, t0: hal::time::tsc(), wait: FILE_RESET_FRAMES });
            }
            Err(e) => {
                bootlog::diag_note(format_args!("midi file: \"{base}\" not played ({e:?})"));
                self.disp.toast.f(S::CannotRead, format_args!(""));
            }
        }
    }

    /// 전면창 파일 연주 멈춤: 그 기기의 16 채널 소리를 끈다
    fn file_play_stop(&mut self) {
        if let Some(p) = self.midi.play.take() {
            let mut ev = [(0u8, 0u32); 48 * 3 + 32 * 3];
            let mut k = 0;
            let mut put = |m: &[u8]| {
                for &b in m {
                    if k < ev.len() {
                        ev[k] = (b, 0);
                        k += 1;
                    }
                }
            };
            msx_core::smf::all_off(&mut put);
            msx_core::smf::reset_ctl(&mut put); // 벤드·컨트롤러도 처음으로 (점검 12번)
            self.m.dev.midi_dev_feed(p.dev, &ev[..k]);
        }
    }

    /// MIDI 합성 세는 값을 프레임마다 가져간다 (어느 고리든 — MSX 가 돌 때뿐 아니라 전면창·창·일시 정지 고리도). 쿠션 깊이도 여기서: 전면창 파일 연주 중이면
    /// [`msx::CUSH_FILE`](약 50 ms 더 늦게, 느린 프레임 셋까지 메움), 아니면 [`msx::CUSH_MSX`]. 이 PC 코어로 못 따라가는 음원이면 한 번 알린다 (제품판도).
    /// 시험판: 10 초 요약 `app: midi synth 10s`, 전면창 파일 연주 중이면 `app: midi file 10s` (기기, 일꾼/이 코어, 늦음·쿠션·늦게 나간 프레임·건너뛴 표본, 버린 바이트·메시지, 음원 MIDI IN 줄)
    fn midi_log_frame(&mut self) {
        self.m.dev.midi_cushion(if self.midi.play.is_some() { msx::CUSH_FILE } else { msx::CUSH_MSX });
        let ps = self.m.dev.midi_pipe_stat_take();
        if ps.too_slow > 0 {
            // 일꾼 코어가 있어도 이 음원을 제때 못 만든다 (2 초 안에 여러 번 쿠션이 비었거나 표본을 건너뜀) — 조용히 지직거리지 않게 한 번 알린다
            self.disp.toast.s("이 PC 의 코어로는 이 MIDI 음원이 너무 느립니다 (소리가 늦거나 끊길 수 있음)");
            bootlog::diag_note(format_args!(
                "app: midi synth too slow for this PC's worker core - cushion ran dry or samples were skipped within 2 s (lighter MIDI device recommended)"
            ));
        }
        if ps.shed > 0 {
            // 일꾼 코어가 없는데 롬 음원이 이 코어의 프레임 시간을 너무 먹어 MIDI 소리를 껐다 (MSX·다른 소리 우선)
            self.disp.toast.s("MIDI 음원이 너무 무거워 소리를 줄였습니다");
            bootlog::diag_note(format_args!("app: midi synth too heavy for this PC (no spare core) - MIDI sound turned off to keep MSX running; change the MIDI setting to try again"));
        }
    }

    /// 프레임마다: 연주 중인 곡에서 이번 프레임 몫(지난 MSX 프레임 표본 수)의 메시지를 그 기기에 시각을 붙여 넣는다.
    /// MSX 프로그램이 MIDI 를 보냈으면 곡을 멈추고 MSX MIDI 를 연주 (마스터님 2026-12-12). 곡이 끝나면 멈춤
    fn file_play_frame(&mut self) {
        let Some(p) = self.midi.play.as_mut() else { return };
        let msx_sent = self.audio.midi_sent_at > p.t0;
        let mut ev = [(0u8, 0u32); 2048];
        let mut k = 0;
        if p.wait > 0 {
            p.wait -= 1;
        } else if !msx_sent && let Some(buf) = self.midi.play_buf.as_deref() {
            let n = if self.audio.last_n > 0 { self.audio.last_n as u32 } else { 800 };
            let rate = msx_types::SAMPLE_RATE_HZ;
            p.smf.step(&buf[..p.len], n, rate, &mut |off, m| {
                let t = (u64::from(off) * msx_types::MSX_CLOCK_HZ / u64::from(rate)) as u32;
                for &b in m {
                    if k < ev.len() {
                        ev[k] = (b, t);
                        k += 1;
                    }
                }
            });
        }
        let (dev, done, next) = (p.dev, p.smf.done(), p.idx.map(|i| i + 1));
        if k > 0 {
            self.m.dev.midi_dev_feed(dev, &ev[..k]);
        }
        if msx_sent {
            self.file_play_stop(); // MSX 프로그램의 MIDI 가 먼저 (마스터님 2026-12-12)
        } else if done {
            // 곡이 끝남: 연주 목록의 다음 곡 (목록을 고르기 창이 빌려 가 있으면 돌아올 때까지 기다림)
            match (next, self.midi.list.as_ref()) {
                (Some(n), Some(l)) if n < l.len() => self.file_play_start(dev, n),
                (Some(n), None) => {
                    if let Some(p) = self.midi.play.as_mut() {
                        p.idx = Some(n - 1); // 그대로 두고 다음 프레임에 다시
                    }
                }
                _ => self.file_play_stop(),
            }
        }
    }

    /// 기종 바꾸기 앞: 꽂힌 MIDI 음원을 MSX 에서 꺼내 다음 세션으로 넘길 꾸러미로 (MIDI 기기는 MSX 와 따로 있는 기계).
    /// 롬을 읽는 중이면 꽂힌 음원과 고르기가 다를 수 있어 지난번에 남은 것만 넘긴다
    fn midi_carry(&mut self) -> MidiCarry {
        self.m.dev.midi_home(); // 일꾼에 가 있는 음원을 되찾은 뒤
        let mut k = core::mem::take(&mut self.midi.spare);
        // 읽는 중에 기종을 바꿔도 이미 꽂힌 음원은 넘긴다 (2026-12-28: 전에는 다 버리고 새 기종에서 처음부터 다시 읽었음).
        // 롬 음원은 고르기를 바꾸면 그 자리에서 빼므로 꽂힌 것은 늘 지금 고르기와 같다. SoundFont 만 아직 안 올라왔을 수 있어 그때는 지문을 어긋나게 줘 다시 읽게 한다
        let loading = self.midi.assets.active();
        let sf = machine_hash(sf_name_of!(self.midi));
        let gs = machine_hash(self.cur.gs_sound_font().unwrap_or(""));
        let mt = MidiCarry::mt_key(self.cur.mt_rom());
        let set = self.cur.sc55_set.unwrap_or(0);
        let sy = &mut self.m.dev.ext.synth;
        if let Some(g) = sy.gm.take() {
            let sf = if loading { !sf } else { sf };
            let gs = if loading { !gs } else { gs };
            k.gm = Some((g, sf, gs));
        }
        if let Some(s) = sy.mt32.take() {
            let cm = sy.cm.take().zip(sy.cm_waves.take()).or(self.midi.cm_spare.take()); // 떼어 둔 것도 같이 넘김 (다음 기종에서 다시 안 읽게)
            k.mt32 = Some((s, mt, cm));
        }
        if let Some(s) = sy.sc55.take() {
            k.sc55 = Some((s, set));
        }
        k
    }
    /// CM-32P 를 CM-64 로 고른 기계(opt 2)가 있을 때만 붙여 둔다: 없으면 떼어 간직하고(메모리는 그대로), 다시 생기면 간직한 것을 붙인다 (2026-12-28)
    fn midi_cm_fit(&mut self) {
        let want = midi_bus_of!(self).is_some_and(|b| b.devs().iter().any(|d| d.kind == msx_core::mididev::MDK_MT32 && d.opt == 2));
        if !want && self.m.dev.ext.synth.cm.is_some() {
            self.m.dev.midi_home();
            let sy = &mut self.m.dev.ext.synth;
            self.midi.cm_spare = sy.cm.take().zip(sy.cm_waves.take());
            msx::enable_cm32p(&mut self.m, None); // 크기 맞춤을 MT-32·CM-32L 쪽으로
        } else if want
            && self.m.dev.ext.synth.cm.is_none()
            && let Some(c) = self.midi.cm_spare.take()
        {
            msx::enable_cm32p(&mut self.m, Some(c));
        }
    }
    fn midi_follow(&mut self) {
        let set = self.cur.sc55_set.unwrap_or(0);
        if let Some(b) = midi_bus_of!(self) {
            self.cur.midi.store(b, set);
        }
        self.midi.synth = self.cur.midi.synth_of_first(self.midi.synth);
    }
    /// 읽어 둔 롬·SoundFont 를 기계에 꽂고 방식을 맞춘다 (읽기가 끝났을 때·한 가지가 끝날 때마다). 아직 읽는 중이면 `midi_wait` 로 그 기계는 소리 없이 대기 (`Msx::midi_apply`)
    fn midi_finish(&mut self) {
        self.m.dev.midi_home(); // 일꾼에 가 있는 음원을 되찾은 뒤 꽂는다 (읽기가 끝난 드문 때)
        self.m.dev.ext.synth.midi_wait = self.midi.assets.active();
        if let Some(sf) = self.midi.assets.sf.take()
            && let Some(g) = self.m.dev.ext.synth.gm.as_deref_mut()
        {
            let _ = g.load_sf2(0, sf);
        }
        if let Some(sf) = self.midi.assets.gs_sf.take()
            && let Some(g) = self.m.dev.ext.synth.gm.as_deref_mut()
        {
            let _ = g.load_sf2(1, sf); // GS 기계의 SoundFont (9.0.23 `GsSoundFont`, 칸 1)
        }
        if let Some(s) = self.midi.assets.mt32.take() {
            msx::enable_mt32(&mut self.m, Some(s));
        }
        // CM-64: 읽어 둔 CM-32P 보드가 있으면 MT-32 에 붙임 (채널 11~16)
        if let (Some(c), Some(w)) = (self.midi.assets.cm32p.take(), self.midi.assets.cm_waves.take()) {
            msx::enable_cm32p(&mut self.m, Some((c, w)));
        }
        if let Some(s) = self.midi.assets.sc88pro.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // SC-88Pro 도 같은 자리
        }
        if let Some(s) = self.midi.assets.sc8820.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // SC-8820 도 같은 자리
        }
        if let Some(s) = self.midi.assets.sc8850.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // SC-8850 도 같은 자리
        }
        if let Some(s) = self.midi.assets.jv1080.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // JV-1080 도 같은 자리 (켜는 시간표는 읽기 진행자가 이미 돌렸음)
        }
        if let Some(s) = self.midi.assets.xv3080.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // XV-3080 도 같은 자리 (켜는 시간표는 읽기 진행자가 이미 돌렸음)
        }
        if let Some(s) = self.midi.assets.mv30.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // MV-30 도 같은 자리 (부팅은 읽기 진행자가 이미 돌렸음)
        }
        if let Some(s) = self.midi.assets.sc88.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // SC-88 도 SC-55 와 같은 자리에 꽂음 (부팅은 읽기 진행자가 이미 돌렸음)
        }
        if let Some(s) = self.midi.assets.sc55.take() {
            msx::enable_sc55_booted(&mut self.m, Some(s)); // 롬 부팅·GS 리셋은 읽기 진행자가 이미 나눠 돌렸음
        }
        use msx_core::gmsynth::GmMode;
        msx::set_midi_synth(
            &mut self.m,
            match self.midi.synth {
                1 => GmMode::Fm,
                3 => GmMode::Mt32,
                4 => GmMode::Sc55,
                _ => GmMode::Sf2,
            },
        );
    }
    /// 기계 구성이 바뀐 뒤 소리 쪽을 맞춘다 (9.0.23 `mt_after_change`: midi_ui_from_bus → midi_synth_apply). `midi.synth`(틀 없는 음원 방식)는 부르는 쪽이 먼저 정해 둠.
    /// 소프트웨어 기계가 새로 생겨 음원 메모리·롬·SoundFont 가 필요하면 지금 메모리를 잡고 **읽기를 시작만** 한다 — 읽기·롬 부팅은 프레임마다 조금씩(`midi_pump`) 하므로 에뮬레이션·소리는 멈추지 않는다.
    /// 읽는 도중에 다시 바꾸거나 기계를 빼도 안전: 같은 일이면 이어 하고, 다른 일이면 새로 시작, 필요 없어졌으면 멈춘다.
    fn midi_refresh(&mut self, t: &BspToken) {
        self.m.dev.midi_home(); // 설정을 바꾼 드문 때 — 아래가 음원 객체를 직접 보므로 먼저 되찾음
        self.midi_attach();
        let set = self.cur.sc55_set.unwrap_or(0);
        if let Some(b) = midi_bus_of!(self) {
            self.cur.midi.store(b, set);
        }
        self.cur.midi_synth = Some(self.midi.synth);
        // 롬을 자동으로 찾는 MT-32 계열: 기계 설정(MT-32 ↔ CM-32L·CM-64)이 바뀌었으면 열려 있던 음원을 닫아 그 묶음으로 다시 읽는다 (2026-12-28)
        let has_mt = midi_bus_of!(self).is_some_and(|b| b.devs().iter().any(|d| d.kind == msx_core::mididev::MDK_MT32));
        if has_mt && self.midi.assets.set_mt_model(self.cur.midi.mt_model()) && self.cur.mt_rom() == ("", "") {
            self.midi.assets.cancel();
            if let Some(e) = self.m.dev.ext.synth.mt32.take() {
                e.close();
            }
        }
        self.midi_cm_fit();
        let port = self.m.dev.io.midi.on
            || self.m.dev.sfg_midi().is_some()
            || self.m.dev.mm_midi().is_some()
            || self.midi.front_port;
        let want_soft = port
            && self
                .m
                .dev
                .ext
                .synth
                .midibus
                .as_deref()
                .is_some_and(shell::midicfg::wants_synth);
        if want_soft {
            if self.m.dev.ext.synth.gm.is_none()
                && let Some(gm) = hal::uefi::alloc_pages(
                    t,
                    core::mem::size_of::<msx_core::gmsynth::Gm5>() + 4096,
                    false,
                )
                .and_then(|mem| hal::place::place(mem, msx_core::gmsynth::Gm5::new()).ok())
            {
                let gm: &'static mut msx_core::gmsynth::Gm5 = gm;
                msx::enable_soft_midi(&mut self.m, Some(gm));
            }
            // 아직 못 읽은 롬·SoundFont (이미 읽었으면 다시 읽지 않음). 롬 풀다운에서 다른 롬·SoundFont 를 골랐으면 새 고르기로 (이미 도는 일은 취소하고 다시)
            if self.midi.assets.set_choice(
                self.cur.mt_rom().0,
                self.cur.mt_rom().1,
                self.cur.sc55_set.unwrap_or(0),
            ) {
                self.midi.assets.cancel();
            }
            // 코어가 모자라면 무거운 롬 음원은 켜지 않음 (일꾼 코어가 하나도 없으면 MSX 가 멈출 수 있어서 — `shell::midibudget`)
            let (want, _) = shell::midibudget::plan(
                self.cur.midi.rom_codes(self.midi.synth),
                self.cur.sc55_set.unwrap_or(0),
                POOL.workers_started(),
            );
            // 이 기종을 전에 읽어 두었으면 그것을 꽂음 (다시 읽지 않음)
            if want.contains(&4)
                && self.m.dev.ext.synth.sc55.is_none()
                && let Some(e) = self.midi.gs_cache.get_mut(usize::from(self.cur.sc55_set.unwrap_or(0))).and_then(Option::take)
            {
                msx::enable_sc55_booted(&mut self.m, Some(e));
            }
            let todo = want.map(|c| {
                let need = match c {
                    2 => {
                        !self.midi.assets.sf_finished()
                            && (self.midi.assets.sf_stale()
                                || self
                                    .m
                                    .dev
                                    .ext
                                    .synth
                                    .gm
                                    .as_deref()
                                    .is_some_and(|g| g.sf2_presets(0) == 0))
                    }
                    3 => self.m.dev.ext.synth.mt32.is_none(),
                    4 => self.m.dev.ext.synth.sc55.is_none(),
                    6 => self.m.dev.ext.synth.cm.is_none() && !self.midi.assets.cm_failed(),
                    5 => {
                        !self.midi.assets.gs_finished()
                            && (self.midi.assets.gs_stale()
                                || self
                                    .m
                                    .dev
                                    .ext
                                    .synth
                                    .gm
                                    .as_deref()
                                    .is_some_and(|g| g.sf2_presets(1) == 0))
                    }
                    _ => false,
                };
                if need { c } else { 0 }
            });
            if todo.iter().any(|&c| c >= 2) {
                if !self.midi.assets.same_job(&todo) {
                    self.midi.assets.start(&todo);
                }
            } else {
                self.midi.assets.cancel();
            }
            self.midi_finish();
        } else {
            self.midi.assets.cancel();
            self.m.dev.ext.synth.midi_wait = false;
            if self.m.dev.ext.synth.midibus.is_some() {
                self.m.dev.midi_apply();
            }
        }
    }
    /// 고칠 게임 DB(`msxromdb.xml`)를 아직 안 읽었으면 통째로 읽는다. 다 못 읽으면 `false` (잘린 글을 도로 쓰지 않게)
    fn db_load(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        scratch: &mut [u8],
    ) -> bool {
        if self.gamedb.is_some() {
            return true;
        }
        let st: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => self
                .link
                .fwv
                .as_deref_mut()
                .map(|f| f as &mut dyn usbmenu::Vol),
        };
        let Some(st) = st else { return false };
        let Some(buf) = hal::uefi::alloc_pages(t, shell::gamedb::MAX, false) else {
            return false;
        };
        let mut got = None;
        blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
            let size =
                usbmenu::size_path(st, tsc_hz, scratch, shell::gamedb::PATH).map(|s| s as usize);
            got = size.filter(|&s| s > 0 && s < buf.len()).filter(|&s| {
                usbmenu::read_path(st, tsc_hz, scratch, shell::gamedb::PATH, buf) == Some(s)
            });
        });
        let Some(n) = got else { return false };
        self.gamedb = Some((buf, n));
        true
    }

    /// 고친 게임 DB 를 USB 에 쓴다. 넘겨받은 USB 는 걸어만 두고 돌아옴 (MSX 가 서지 않게 — 실패는 `SramCtl` 이 알림)
    fn db_write(
        &mut self,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        scratch: &mut [u8],
    ) -> bool {
        let Some((buf, len)) = self.gamedb.as_ref() else {
            return false;
        };
        let (data, path) = (&buf[..*len], shell::gamedb::PATH);
        if self.misc.sram_ctl.is_some()
            && let Some(st) = usbio.as_mut()
            && usbmenu::sram_post(st, tsc_hz, path, data, scratch).is_ok()
        {
            return true;
        }
        let st: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => self
                .link
                .fwv
                .as_deref_mut()
                .map(|f| f as &mut dyn usbmenu::Vol),
        };
        let Some(st) = st else { return false };
        let mut ok = false;
        blocking(&mut self.sd.dev, &mut self.pace, &mut self.perf, || {
            ok = st.save_big(tsc_hz, path, data, scratch) == usbmenu::SaveRes::Saved
        });
        ok
    }

    /// 탐색기에서 연 게임이 DB 에 없으면 메모리의 DB 에 덧붙인다 (`shell::gamedb::add_new`). `loaded` = 이미 읽어 둔 DB 글 —
    /// 있으면 USB 를 다시 읽지 않고 옮겨 쓴다
    #[allow(clippy::too_many_arguments)]
    fn db_auto_add(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        set_scratch: &mut Option<&'static mut [u8]>,
        loaded: &[u8],
        hex: &msx_core::romdb::Hex,
        name: &str,
        dsk: bool,
    ) {
        db_clock(t);
        if self.gamedb.is_none()
            && !loaded.is_empty()
            && loaded.len() < shell::gamedb::MAX - 1
            && let Some(buf) = hal::uefi::alloc_pages(t, shell::gamedb::MAX, false)
        {
            buf[..loaded.len()].copy_from_slice(loaded);
            self.gamedb = Some((buf, loaded.len()));
        }
        if set_scratch.is_none() {
            *set_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
        }
        if let Some(scr) = set_scratch.as_deref_mut()
            && self.db_load(t, tsc_hz, usbio, scr)
            && let Some((buf, len)) = self.gamedb.as_mut()
            && shell::gamedb::add_new(buf, len, hex, name, dsk)
        {
            self.gamedb_dirty = true;
            bootlog::diag_note(format_args!("gamedb: added \"{name}\""));
        }
    }

    /// 프레임마다: 자동으로 더한 것이 있고 걸린 저장이 없으면 USB 에 쓴다
    fn db_flush(
        &mut self,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        set_scratch: &mut Option<&'static mut [u8]>,
    ) {
        if !self.gamedb_dirty || shell::doneroute::sram_busy() || shell::doneroute::bg_busy() {
            return;
        }
        let Some(scr) = set_scratch.as_deref_mut() else {
            return;
        };
        self.gamedb_dirty = false;
        if !self.db_write(tsc_hz, usbio, scr) {
            self.disp.toast.f(S::MbDbFail, format_args!(""));
        }
    }

    /// 슬롯 `n` 의 게임이 지금 기종·음원에서 잘 된다고 게임 DB 에 적는다 (메뉴에서 고른 한 번의 일)
    fn db_register(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        set_scratch: &mut Option<&'static mut [u8]>,
        tier: usize,
        n: usize,
    ) {
        let Some(hex) = self.cs.specials.game(n) else {
            return;
        };
        db_clock(t);
        if set_scratch.is_none() {
            *set_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
        }
        let sound = db_sounds(&self.m);
        let mut name = shell::toolwin::Txt::<160>::new();
        name.push(rom_title(&self.cs.sram_rom[n]));
        let mut ok = false;
        if let Some(scr) = set_scratch.as_deref_mut()
            && self.db_load(t, tsc_hz, usbio, scr)
            && let Some((buf, len)) = self.gamedb.as_mut()
            && shell::gamedb::register(buf, len, &hex, tier, sound, name.as_str())
        {
            ok = self.db_write(tsc_hz, usbio, scr);
        }
        if ok {
            self.disp
                .toast
                .f(S::MbDbSaved, format_args!("{}", name.as_str()));
        } else {
            self.disp.toast.f(S::MbDbFail, format_args!(""));
        }
    }

    /// 프레임마다: 롬·SoundFont 읽기를 시간 한도(약 3 ms) 안에서 한 걸음 진행 (읽는 곳은 넘겨받은 USB, 없으면 펌웨어 볼륨). 끝났거나 결과가 나왔으면 꽂는다 (`midi_finish`)
    fn midi_pump(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        set_scratch: &mut Option<&'static mut [u8]>,
    ) {
        self.m.dev.set_midi_fx(self.cur.midi_fx()); // 공간 음향·MT-32 소리 설정 (같은 값이면 아무 일 없음 — 기계를 새로 만든 뒤에도 따라감)
        // 시험음 (MIDI 탭): 0.9 초가 지나면 끔
        if let Some((_, _, _, off)) = self.midi.test
            && hal::time::tsc() >= off
        {
            self.midi_test_stop();
        }
        if self.midi.assets.active() {
            if set_scratch.is_none() {
                *set_scratch = hal::uefi::alloc_pages(t, io_boot::CH, false);
            }
            let st: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                None => self
                    .link
                    .fwv
                    .as_deref_mut()
                    .map(|f| f as &mut dyn usbmenu::Vol),
            };
            match (st, set_scratch.as_deref_mut()) {
                (Some(st), Some(scr)) => {
                    let t0 = hal::time::tsc();
                    let limit = tsc_hz / 300;
                    let (mut src, mut al, mut say_fn) = (
                        usbmenu::VolSrc::new(st, tsc_hz, scr),
                        MidiAlloc(t),
                        |a: core::fmt::Arguments<'_>| {
                            bootlog::diag_note(format_args!("midi load: {a}")); // 음원을 뺀 까닭이 로그 파일에도 남게
                            say(t, a)
                        },
                    );
                    // 오래 걸리는 롬 음원 켜기(XV-3080)는 일꾼 칸 4 에 맡기고 기다리지 않는다 (일꾼이 없으면 이 코어의 몫 안에서)
                    self.midi.assets.step_with(
                        &mut shell::midiload::Cx {
                            src: &mut src,
                            al: &mut al,
                            say: &mut say_fn,
                            sf_name: sf_name_of!(self.midi),
                            gs_name: self.cur.gs_sound_font().unwrap_or(""),
                        },
                        &mut || hal::time::tsc() - t0 < limit,
                        self.m.dev.ext.fork.0,
                    );
                }
                _ => self.midi.assets.cancel(), // 읽을 볼륨이 없음: 포기 (FM 으로)
            }
            if !self.midi.assets.active() || self.midi.assets.has_result() {
                self.midi_finish();
            }
        }
        // 읽는 데 오래(0.5 초 넘게) 걸리면 알림 띠에 "읽는 중: 이름 퍼센트" 를 프레임마다 새로 올리고, 끝나거나 취소되면 우리 띠만 지운다 (9.0.23 은 SoundFont 를 읽을 때 알림만 띄움)
        if self.midi.assets.active() {
            let now = hal::time::tsc();
            if self.midi.prog_t0 == 0 {
                self.midi.prog_t0 = now;
            }
            // 다음 코드를 고르는 사이(`progress` 가 `None`)에는 앞 글을 그대로 둠
            if let Some((name, pct)) = self.midi.assets.progress()
                && now - self.midi.prog_t0 > tsc_hz / 2
            {
                let (lname, lpct) = self.midi.prog_last;
                let pct = if lname == name { pct.max(lpct) } else { pct };
                // 글이 바뀔 때, 또는 띠가 다른 글로 덮였을 때만 다시 올림
                let shown = self.midi.prog_on && self.disp.toast.until > now + tsc_hz / 2 && self.disp.toast.text().starts_with(tr(S::MbMidiLoading));
                if (name, pct) != self.midi.prog_last || !shown {
                    self.disp
                        .toast
                        .two(S::MbMidiLoading, format_args!("{name} {pct}%"));
                    self.midi.prog_last = (name, pct);
                }
                self.midi.prog_on = true;
            }
        } else {
            self.midi.prog_t0 = 0;
            self.midi.prog_last = ("", 0);
            if core::mem::take(&mut self.midi.prog_on)
                && self.disp.toast.text().starts_with(tr(S::MbMidiLoading))
            {
                self.disp.toast.until = 0;
            }
        }
    }
    /// 슬롯 배치표 값 (9.0.23 `slot_label`): 기본 슬롯 0~3 마다 칸 4개 — 카트리지 자리(꽂힌 롬 이름·"Blank"), 기종 구역(RAM·롬 파일 이름·DISK·PAC), 아무것도 없으면 "Blank"
    #[allow(clippy::needless_range_loop)] // 칸 번호가 비교에도 쓰임
    /// `preview` = `(속성 창에서 지금 고른 슬롯 확장, 기종이 원래 나눈 슬롯)`: 고르는 즉시 배치표가 그 모양으로 보이게 (실제 적용은 창을 나갈 때)
    fn slot_map(
        &self,
        prof: &Profile<'_>,
        preview: Option<(u8, [i32; 4])>,
    ) -> shell::propwin::SlotMap {
        use msx_core::profile::RegionType;
        use shell::propwin::{SlotCell, SlotMap};
        let mut m = SlotMap::new();
        // 슬롯 확장 비트 k = 카트리지 슬롯 k 번째가 놓인 기본 슬롯 (`expand_clamp` 와 같은 차례)
        let mut bit_ps = [usize::MAX; 2];
        for (k, es) in prof
            .ext_slot
            .iter()
            .filter(|e| (0..=3).contains(*e))
            .take(2)
            .enumerate()
        {
            bit_ps[k] = *es as usize;
        }
        for ps in 0..4usize {
            let mut sub = self.m.mem.subslotted.get(ps).copied().unwrap_or(false);
            if let Some((want, native)) = preview
                && let Some(k) = bit_ps.iter().position(|&b| b == ps)
            {
                sub = (native[ps] != 0) ^ (want >> k & 1 != 0);
            }
            m.sub[ps] = sub;
            for ss in 0..if sub { 4usize } else { 1 } {
                let mut cell = SlotCell::EMPTY;
                // 카트리지 자리
                for (n, at) in self.m.dev.slots.cart_at.iter().enumerate().take(8) {
                    if let Some((cp, cs)) = *at
                        && cp == ps
                        && (!sub || cs == ss)
                    {
                        let present = self.m.dev.slots.carts.get(n).is_some_and(Option::is_some);
                        let rom = self.cs.sram_rom[n];
                        cell.cart = n as i8;
                        if present && rom.1 > 0 {
                            let mut nm = [0u8; 40];
                            let k = base40(&rom.0[..rom.1], &mut nm);
                            cell.push(core::str::from_utf8(&nm[..k]).unwrap_or("ROM"));
                        } else {
                            cell.push(if present { "ROM" } else { "Blank" });
                        }
                        cell.kind = if present { 3 } else { 2 };
                        break;
                    }
                }
                if cell.cart < 0 {
                    let mut k = 0;
                    for r in prof.regions() {
                        if usize::from(r.slot) != ps || (sub && usize::from(r.sub) != ss) {
                            continue;
                        }
                        if matches!(r.kind, RegionType::Ram | RegionType::RamMapper) {
                            if k == 0 {
                                cell.push("RAM");
                                k = 1;
                            }
                            continue;
                        }
                        let b = r.file.rsplit(['/', char::from(92u8)]).next().unwrap_or("");
                        let b = if !b.is_empty() {
                            b
                        } else if r.kind == RegionType::DiskRom {
                            "DISK"
                        } else if r.kind == RegionType::Pac {
                            "PAC (SRAM)"
                        } else if r.kind == RegionType::Y8960 {
                            "Y8960"
                        } else {
                            "ROM"
                        };
                        if k > 0 && cell.text().contains(b) {
                            continue;
                        }
                        if k > 0 {
                            cell.push(" + ");
                        }
                        cell.push(b);
                        k = 1;
                    }
                    cell.kind = if k > 0 {
                        1
                    } else {
                        cell.push("Blank");
                        0
                    };
                }
                m.cell[ps][ss] = cell;
            }
        }
        m
    }
    /// 뒤에서 읽는 롬의 한 걸음 (프레임마다). 다 읽었으면(또는 못 읽으면) 그 장치를 스위치처럼 켠다 — 설정은 켜졌을 때만 바뀜
    fn rom_pump(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        name: &str,
    ) {
        if !self.romjob.wants.any() {
            return;
        }
        let Some(rom) = self
            .romjob
            .step(t, tsc_hz, vol_of(usbio, &mut self.link.fwv))
        else {
            return;
        };
        let data = self.romjob.take(rom);
        let (m, mixer, cur, sx) = (
            &mut self.m,
            &mut self.audio.mixer,
            &mut self.cur,
            &mut self.cs.specials,
        );
        if rom == shell::romload::Rom::Moon
            && let Some(d) = data
            && let Some(ram) = m
                .dev
                .ext
                .moon
                .moon_ram
                .take()
                .or_else(|| hal::uefi::alloc_pages(t, msx_core::opl4::RAM_SIZE, false))
        {
            m.dev.ext.moon.moon_rom = d;
            m.dev.ext.moon.moon_ram = Some(ram);
        }
        // 볼륨은 주지 않음: MoonSound 롬이 없으면 실패, Makoto 리듬 롬이 없으면 빈 것(리듬만 무음)
        let r = shell::sndsw::set(
            m,
            mixer,
            cur,
            rom.cell(),
            2,
            &mut extdev::SwHost {
                t,
                vol: None,
                tsc_hz,
                sx,
                makoto_rom: Some(data.unwrap_or(&[])),
            },
        );
        self.snd_changed(r, name);
        self.rom_done = Some(r.is_ok());
    }

    /// 소리 탭 스위치를 바꾼 뒤: 믹서를 기계에, 실패 알림, 기종 기록
    fn snd_changed(&mut self, r: Result<(), msx::SndDev>, name: &str) {
        apply_mix(&mut self.m.dev, &self.audio.mixer);
        if let Err(d) = r {
            let need = if d == msx::SndDev::Moon {
                extdev::MOON_ROMS[0].trim_start_matches('\\')
            } else {
                d.ch().name()
            };
            self.disp.toast.two(S::MbLoadError, format_args!("{need}"));
        }
        if self.cur.resume_flags() != (false, false) {
            self.cur.snd_env_store(name);
        }
    }

    /// 소리 탭 칸의 모습 (롬을 기다리는 칸은 켠 것으로)
    fn snd_view(&self) -> shell::sndsw::View {
        let mut v = shell::sndsw::view(&self.m.dev, &self.audio.mixer, &self.cur);
        self.romjob.wants.overlay(&mut v);
        v
    }

    /// 끝내기·기종 바꾸기 앞: 읽던 롬을 마저 읽어 켠다 (그래야 설정에 남음). 최대 15 초
    fn rom_finish(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        usbio: &mut Option<io_boot::Storage>,
        name: &str,
    ) {
        let end = hal::time::tsc() + 15 * tsc_hz;
        while self.romjob.wants.any() && hal::time::tsc() < end {
            self.romjob.hurry();
            self.rom_pump(t, tsc_hz, usbio, name);
            if let Some(st) = usbio.as_mut() {
                usbmenu::pump(st, self.link.hard.as_mut(), self.link.disk_sync.as_mut());
            }
            core::hint::spin_loop();
        }
    }

    /// 속성 창 열기 (3차 A `shell::propwin`, 9.0.23 `open_props`): 지금 값으로 창을 채우고 MSX 화면을 올린다. `vid_outs` = 화면 출력 장치 수
    fn props_open<P: shell::screen::Par>(
        &mut self,
        t: &BspToken,
        par: &P,
        tab: shell::propwin::Tab,
        vid_outs: u8,
        vid: shell::fx::Video,
        usbio: &Option<io_boot::Storage>,
    ) -> PropsRun {
        let win = shell::propwin::PropWin::new(tab);
        let mut pv = shell::propwin::Props {
            vid,
            v9990: self.m.dev.video.v9.is_some(),
            vdp_kind: self.cur.vdp_kind.unwrap_or(0).min(2),
            v9968_fast: self.cur.v9968_fast != Some(false),
            vid_sharp: self.cur.vid_sharp != Some(false),
            vdp_own: vdp_own_of(&self.m),
            icons: self.disp.icons.mode(),
            r800: false, // props_step 이 기종을 보고 채움 (turbo R 만)
            r800_pct: if self.m.r800_pct == 0 {
                100
            } else {
                u64::from(self.m.r800_pct)
            },
            speed: self.pace.speed_pct,
            speed_max: self.pace.speed_max,
            slot_expand: self.cur.slot_expand.unwrap_or(0),
            slot_keep: 3, // OFF 는 늘 안의 것을 기억 — RESET 단추를 누른 슬롯만 비트가 꺼져 돌아온다
            slot_cells: [0; 2], // props_step 이 채움
            slot_lock: 0, // props_step 이 기종을 보고 채움
            fw_switch: self.cur.fw_switch == Some(true),
            auto_ctrl: self.cur.auto_ctrl != Some(false),
            boot_ctrl: self.cur.boot_ctrl == Some(true),
            disk_accel: self.cur.disk_accel != Some(false),
            vdp_timing: self.m.dev.video.vdp.progressive,
            shot_full: self.cur.shot_full != Some(false),
            spr_hide: self.m.dev.video.vdp.spr_hide,
            spr_nolimit: self.m.dev.video.vdp.spr_nolimit,
            snd: self.snd_view(),
            engine: [
                self.cur.opll_engine.unwrap_or(0),
                self.cur.audio_engine.unwrap_or(0),
            ],
            video_out: self.cur.video_out.unwrap_or(0),
            video_outs: vid_outs,
            audio_out: self.cur.audio_out.unwrap_or(0),
            audio_has: self.sd.present.bits(),
            audio_now: self.snd_now(),
            audio_usb: self.sd.usb_name,
            volume: self.audio.mixer.master,
            stereo: self.audio.mixer.stereo,
            midi_synth: self.cur.midi_synth.unwrap_or(2),
            resume1: self.cur.resume_flags().0,
            resume2: self.cur.resume_flags().1,
            midi_devs: self.midi_kinds(),
            midi_plug: 0,
            midi_rx: [0xFFFF; msx_core::mididev::MIDI_DEV_MAX],
            midi_port: [msx_core::mididev::MDP_ANY; msx_core::mididev::MIDI_DEV_MAX],
            midi_jacks: 0,
            midi_hw: false,
            midi_pack: false,
            midi_jack_on: 7,
            midi_rom: [shell::propwin::Buf::new(); msx_core::mididev::MIDI_DEV_MAX],
            midi_stat: [shell::propwin::Txt::new(); msx_core::mididev::MIDI_DEV_MAX],
            midi_bad: 0,
            midi_opt: [0; msx_core::mididev::MIDI_DEV_MAX],
            midi_workers: 0, // `midi_props` 가 채움
            midi_gs_set: 0,
            midi_vol: [100; msx_core::mididev::MIDI_DEV_MAX],
            midi_pan: [0; msx_core::mididev::MIDI_DEV_MAX],
            midi_mute: 0,
            midi_lvl: [0; msx_core::mididev::MIDI_DEV_MAX],
            midi_lv: [shell::midistat::Level::Ok; msx_core::mididev::MIDI_DEV_MAX],
            midi_sub: 0,
            fx: self.cur.midi_fx(),
            midi_in: false,
            midi_in_port: 0,
            midi_in_dev: false,
        };
        self.midi_props(&mut pv, usbio);
        self.rom_done = None;
        if self.disp.behind.is_none() {
            self.disp.scr.invalidate();
            let _ = self.disp.scr.present_with(
                self.disp.back,
                &self.m.dev.video.vdp,
                self.m.dev.video.v9.as_ref(),
                par,
            );
            self.disp.blit_all(t);
        }
        self.disp.live_dirty = None;
        self.menu.wptr = false; // 포인터는 창을 연 뒤 처음 움직이거나 누를 때부터
        PropsRun {
            win,
            pv,
            status: "",
            redraw: true,
            next: None,
            done: false,
        }
    }
    /// 속성 창의 한 프레임: 다시 그릴 일이 있으면 그리고, 키를 받아 창에 넘긴다. 바꾸면 곧바로 기계·믹서·설정에 넣는다(저장은 자동).
    /// "열기 >" 줄은 `run.next` 에 담고 닫는다(`run.done`). `prof`·`native_sub` = 기종 정보(슬롯 확장 검사)
    #[allow(clippy::too_many_arguments)]
    fn props_step(
        &mut self,
        t: &BspToken,
        tsc_hz: u64,
        pers: &mut usbmenu::Persist,
        mk: &mut MenuKeys,
        usbio: &mut Option<io_boot::Storage>,
        set_scratch: &mut Option<&'static mut [u8]>,
        prof: &Profile<'_>,
        native_sub: [i32; 4],
        sc: u32,
        name: &str,
        video: &mut shell::fx::Video,
        run: &mut PropsRun,
    ) {
        mk.topic = shell::scrhelp::PROPS;
        let PropsRun {
            win,
            pv,
            status,
            redraw,
            next,
            done,
        } = run;
        // 소리 출력 목록: USB 소리 장치가 꽂히고 빠지면 곧바로 목록·소리 나는 곳이 바뀐다 (창이 떠 있는 동안에도, 바뀐 때만 다시 그림)
        snd_follow(&mut self.sd, &mut self.audio.snd, self.cur.audio_out.unwrap_or(0));
        let (has, now) = (self.sd.present.bits(), self.snd_now());
        if (pv.audio_has, pv.audio_now, pv.audio_usb) != (has, now, self.sd.usb_name) {
            (pv.audio_has, pv.audio_now, pv.audio_usb) = (has, now, self.sd.usb_name);
            *redraw = true;
        }
        // 기종 내장 장치가 든 슬롯은 켤 수 없다 — 창이 흐리게 보이고 키가 건너뜀 (`expand_clamp` 가 모두 켠 값에서 못 받는 비트)
        let lock = 3 ^ msx::expand_clamp(prof, native_sub, 3).0;
        pv.r800 = prof.s1990;
        if pv.slot_lock != lock {
            pv.slot_lock = lock;
            *redraw = true;
        }
        // 확장 카트리지 그림의 서브슬롯: 지금 확장이면 꽂힌 카트리지, 꺼져 있으면 기억해 둔 것
        let units = expand_units(prof);
        let now_exp = self.cur.slot_expand.unwrap_or(0);
        let mut cells = [0u8; 2];
        for (k, unit) in units.iter().enumerate() {
            if now_exp >> k & 1 != 0 {
                for c in self.m.dev.slots.carts.iter().flatten() {
                    if Some(c.slot) == *unit {
                        cells[k] |= 1 << (c.sub & 3);
                    }
                }
            } else {
                for (ss, cell) in self.cur.exp.cells[k].iter().enumerate() {
                    if !cell.is_empty() {
                        cells[k] |= 1 << ss;
                    }
                }
            }
        }
        if pv.slot_cells != cells {
            pv.slot_cells = cells;
            *redraw = true;
        }
        // 뒤에서 읽던 롬이 끝남: 칸을 다시 채우고, 못 켰으면 창에도 알림
        if let Some(ok) = self.rom_done.take() {
            pv.snd = self.snd_view();
            pv.stereo = self.audio.mixer.stereo;
            if !ok {
                *status = tr(S::MbLoadError);
            }
            *redraw = true;
        }
        if *redraw || core::mem::take(&mut self.disp.live_redraw) {
            *redraw = false;
            if win.tab == shell::propwin::Tab::Emu {
                win.slots = self.slot_map(prof, Some((pv.slot_expand, native_sub)));
            }
            let ptr =
                self.menu
                    .wptr
                    .then_some((self.menu.ptr_x as u32, self.menu.ptr_y as u32, sc));
            self.disp.paint(t, ptr, |cv| {
                win.draw(cv, &font::SMALL, sc, pv, name, status)
            });
        }
        let (keys, nk) = mk.poll(t, usbio.as_mut());
        // 키 다음에 마우스를 같은 길로 (`Ok` = 키, `Err` = 마우스)
        let mouse = self.win_ptr();
        for input in keys
            .iter()
            .take(nk)
            .flatten()
            .map(|k| Ok(*k))
            .chain(mouse.map(Err))
        {
            *redraw = true;
            let ev = match input {
                Ok(k) => win.key(k, pv),
                Err(m) => win.mouse(&m, pv),
            };
            match ev {
                shell::propwin::PropEvent::Changed => {
                    if (pv.speed, pv.speed_max) != (self.pace.speed_pct, self.pace.speed_max) {
                        (self.pace.speed_pct, self.pace.speed_max) = (pv.speed, pv.speed_max);
                        if let Some(h) = self.sd.dev.as_mut() {
                            shell::audio::silence_ring(h); // 속도가 바뀌면 소리를 끊고 새 박자로 (A_SPEED_* 와 같음)
                        }
                        self.pace.target = hal::time::tsc();
                        self.perf.resume(self.pace.target);
                    }
                    (
                        self.m.dev.video.vdp.progressive,
                        self.m.dev.video.vdp.spr_hide,
                        self.m.dev.video.vdp.spr_nolimit,
                    ) = (pv.vdp_timing, pv.spr_hide, pv.spr_nolimit);
                    if prof.s1990
                        && pv.r800_pct
                            != if self.m.r800_pct == 0 {
                                100
                            } else {
                                u64::from(self.m.r800_pct)
                            }
                    {
                        self.m.r800_pct = pv.r800_pct as u32; // R800 속도 (Z80 과 따로, 기계 상태에 들어감)
                    }
                    if pv.icons != self.disp.icons.mode() {
                        self.disp.icons.off = pv.icons == shell::status::IconsMode::Off;
                        self.disp.icons.always = pv.icons == shell::status::IconsMode::Always;
                        self.disp.scr.invalidate_margins();
                    }
                    if pv.vid != *video {
                        *video = pv.vid; // 화면·효과 탭: 바꾸면 곧바로 화면에
                        self.disp.scr.set_video(*video);
                    }
                    if (pv.volume, pv.stereo) != (self.audio.mixer.master, self.audio.mixer.stereo)
                    {
                        (self.audio.mixer.master, self.audio.mixer.stereo) = (pv.volume, pv.stereo);
                        apply_mix(&mut self.m.dev, &self.audio.mixer);
                    }
                    // 소리 탭의 FM 음원 엔진: 바꾼 것만 설정에, 소리 코어에는 `apply_engines` 한 곳에서
                    if pv.engine
                        != [
                            self.cur.opll_engine.unwrap_or(0),
                            self.cur.audio_engine.unwrap_or(0),
                        ]
                    {
                        (self.cur.opll_engine, self.cur.audio_engine) =
                            (Some(pv.engine[0]), Some(pv.engine[1]));
                        shell::sndsw::apply_engines(&mut self.m, &self.cur);
                    }
                    // 기종 상태 저장 1·2 (9.0.23 `Resume`·`Resume2` — 이 세션의 저장 모드는 그대로, 끄면 그 순간부터 기록을 멈춤, 켜는 것은 다음 부팅부터)
                    if (pv.resume1, pv.resume2) != self.cur.resume_flags() {
                        self.cur.change_resume_flags(pv.resume1, pv.resume2);
                        let e = &mut *pers.envs;
                        e.set_resume(e.mode(), pv.resume1, pv.resume2);
                    }
                    // 슬롯 확장 (9.0.23 `set_expand`): 받을 수 없는 비트(기종 내장 장치가 든 슬롯·없는 슬롯)는 되돌림. 바뀐 값은 창을 나갈 때 묻고 적용(`App::expand_apply`)
                    let (fixed, locked) = msx::expand_clamp(prof, native_sub, pv.slot_expand);
                    if locked {
                        self.disp.toast.f(S::ExpandLocked, format_args!(""));
                    }
                    pv.slot_expand = fixed;
                    // VDP 종류: 설정에 넣고 알림 — 옵션 창을 닫으면 기종을 다시 시작 (메인 고리 맨 앞, `App::vdp_boot` 와 다를 때)
                    if pv.vdp_kind != self.cur.vdp_kind.unwrap_or(0).min(2) {
                        self.cur.vdp_kind = Some(pv.vdp_kind);
                        if pv.vdp_kind != self.vdp_boot {
                            self.disp.toast.f(S::VdpRestart, format_args!(""));
                        }
                    }
                    // 다시 시작한 뒤 쓰이는 값은 설정에만 (자동 저장)
                    self.cur.fw_switch = Some(pv.fw_switch);
                    self.cur.shot_full = Some(pv.shot_full);
                    self.cur.v9968_fast = Some(pv.v9968_fast);
                    self.cur.vid_sharp = Some(pv.vid_sharp);
                    self.m.dev.video.vdp.force_hs = pv.v9968_fast; // 바로 반영 (다음 VDP 명령부터)
                    (self.cur.auto_ctrl, self.cur.boot_ctrl, self.cur.disk_accel) =
                        (Some(pv.auto_ctrl), Some(pv.boot_ctrl), Some(pv.disk_accel));
                    (self.cur.video_out, self.cur.audio_out) =
                        (Some(pv.video_out), Some(pv.audio_out));
                    if self.cur.midi_synth != Some(pv.midi_synth) {
                        // MIDI 방식을 실행 중에 바꿈: 기계 줄도 그 방식의 기계 하나로 (9.0.23 `midi_bus_from_ui` — 음량·좌우·채널은 이어감) → 기계 틀을 다시 꽂고 소리 쪽을 맞춤
                        self.cur.midi.from_ui(pv.midi_synth);
                        self.midi.synth = pv.midi_synth;
                        if let Some(b) = midi_bus_of!(self) {
                            self.cur.midi.build(self.midi.synth, b);
                        }
                        self.midi_refresh(t);
                        self.midi_props(pv, usbio);
                        self.disp.toast.f(S::MidiSynthSet, format_args!(""));
                    }
                    *status = tr(S::Changed);
                }
                // 소리 탭의 스위치: 곧바로 기계·믹서·설정에. 처음 켜는 MoonSound·Makoto 는 롬을 뒤에서 읽고 다 읽으면 켬 (`App::rom_pump`)
                shell::propwin::PropEvent::SndSet(cell, v) => {
                    self.romjob.asked(vol_of(usbio, &mut self.link.fwv));
                    let ext = &self.m.dev.ext;
                    let need = [
                        !self.m.dev.snd_dev_on(msx::SndDev::Moon)
                            && (ext.moon.moon_rom.len() < 1 << 20 || ext.moon.moon_ram.is_none()),
                        !self.m.dev.snd_dev_on(msx::SndDev::Makoto) && !ext.makoto.present(),
                    ];
                    let plan = self.romjob.wants.click(usize::from(cell), v, need);
                    let mut r = Ok(());
                    for &(c, v) in plan.acts() {
                        let (m, mixer, cur, sx) = (
                            &mut self.m,
                            &mut self.audio.mixer,
                            &mut self.cur,
                            &mut self.cs.specials,
                        );
                        r = r.and(shell::sndsw::set(
                            m,
                            mixer,
                            cur,
                            usize::from(c),
                            v,
                            &mut extdev::SwHost {
                                t,
                                vol: None,
                                tsc_hz,
                                sx,
                                makoto_rom: None,
                            },
                        ));
                    }
                    self.snd_changed(r, name);
                    // 창이 떠 있는 동안은 알림 띠가 안 보이므로 창에도
                    *status = tr(if r.is_ok() {
                        S::Changed
                    } else {
                        S::MbLoadError
                    });
                    pv.snd = self.snd_view();
                    pv.stereo = self.audio.mixer.stereo;
                }
                shell::propwin::PropEvent::Open(a) => {
                    *next = Some(a);
                    *done = true;
                }
                // MIDI 탭: 기계 꽂기·빼기 (9.0.23 `mt_dd_apply` 5100·`mt_row_op` 빼기 → `mt_after_change`)
                shell::propwin::PropEvent::MidiPlug(kind) => {
                    let set = self.cur.sc55_set.unwrap_or(0);
                    if self.midi_blocked(None, kind, set, msx_core::mididev::class(kind).name, status) {
                        continue;
                    }
                    if kind == msx_core::mididev::MDK_MT32 && self.mt_other(None) {
                        self.mt_refuse(status);
                        continue;
                    }
                    // GS 롬 기계가 이미 있으면 둘째 GS 는 GS SoundFont 로 꽂는다 (롬 음원 자리는 하나)
                    let opt = u8::from(kind == msx_core::mididev::MDK_GS && self.gs_rom_other(None));
                    let plugged = midi_bus_of!(self).and_then(|b| {
                        let i = b.plug(kind, opt)?;
                        b.dev[i].opt = opt;
                        if kind == msx_core::mididev::MDK_MT32 {
                            b.dev[i].rx_mask = 0x03FE; // 실기 기본 2~10
                        }
                        self.cur.midi.recall(&mut b.dev[i], set); // 이 기종을 전에 쓴 적이 있으면 그 설정 (2026-12-12)
                        Some(i)
                    });
                    if plugged.is_some() {
                        self.midi_follow();
                        self.disp.toast.f(
                            S::MidiPlugged,
                            format_args!("{}", msx_core::mididev::class(kind).name),
                        ); // X86 MIDI 를 자동으로 꽂았으면 그 알림이 나중이라 보임
                        self.midi_refresh(t);
                        pv.midi_synth = self.midi.synth;
                        self.midi_props(pv, usbio);
                        *status = tr(S::Changed);
                    } else {
                        self.disp.toast.f(S::MidiFull, format_args!(""));
                        *status = tr(S::MidiFull);
                    }
                }
                // GS 기종을 골라 꽂기: GS 기계를 꽂고 그 기종으로 정한다 (이미 다른 기종 음원이 열려 있으면 닫아 다시 읽음)
                shell::propwin::PropEvent::MidiPlugModel(set) => {
                    let name = shell::propwin::GS_MODELS.iter().find(|m| m.1 == set).map_or("GS", |m| m.0);
                    if self.midi_blocked(None, msx_core::mididev::MDK_GS, set, name, status) {
                        continue;
                    }
                    if self.gs_rom_other(None) {
                        self.gs_rom_refuse(status);
                        continue;
                    }
                    let plugged = midi_bus_of!(self).and_then(|b| {
                        let i = b.plug(msx_core::mididev::MDK_GS, 0)?;
                        b.dev[i].opt = 0;
                        self.cur.midi.recall(&mut b.dev[i], set); // 이 기종을 전에 쓴 적이 있으면 그 설정 (2026-12-12)
                        Some(i)
                    });
                    if plugged.is_some() {
                        let old = self.cur.sc55_set.unwrap_or(0);
                        self.cur.sc55_set = Some(set);
                        if old != set {
                            self.gs_stash(old);
                        }
                        self.midi_follow();
                        self.disp.toast.f(
                            S::MidiPlugged,
                            format_args!("{}", shell::propwin::GS_MODELS.iter().find(|m| m.1 == set).map_or("GS", |m| m.0)),
                        );
                        self.midi_refresh(t);
                        pv.midi_synth = self.midi.synth;
                        self.midi_props(pv, usbio);
                        *status = tr(S::Changed);
                    } else {
                        self.disp.toast.f(S::MidiFull, format_args!(""));
                        *status = tr(S::MidiFull);
                    }
                }
                shell::propwin::PropEvent::MidiUnplug(i) => {
                    let kind = self.midi_kinds()[i];
                    self.midi_test_stop();
                    if let Some(b) = midi_bus_of!(self) {
                        b.unplug(i);
                    }
                    self.midi_follow();
                    self.disp.toast.f(
                        S::MidiUnplugged,
                        format_args!("{}", msx_core::mididev::class(kind).name),
                    );
                    self.midi_refresh(t);
                    pv.midi_synth = self.midi.synth;
                    self.midi_props(pv, usbio);
                    *status = tr(S::Changed);
                }
                // 기계 순서 바꾸기 (9.0.23 Shift+↑/↓: 두 기계를 맞바꾸고 `mt_after_change`)
                shell::propwin::PropEvent::MidiMove(i, d) => {
                    let j = (i as i32 + i32::from(d)).max(0) as usize;
                    self.midi_test_stop();
                    if let Some(b) = midi_bus_of!(self) {
                        b.swap(i, j);
                    }
                    self.midi_follow();
                    self.midi_refresh(t);
                    pv.midi_synth = self.midi.synth;
                    self.midi_props(pv, usbio);
                    *status = tr(S::MidiMoved);
                }
                // 받는 채널·단자 (9.0.23 `mt_dd_apply` 의 채널·단자 줄): 기계에 넣고 설정 줄로
                shell::propwin::PropEvent::MidiDevSet(i) => {
                    if let Some(b) = midi_bus_of!(self)
                        && i < b.n
                    {
                        b.dev[i].rx_mask = pv.midi_rx[i];
                        b.dev[i].port = pv.midi_port[i];
                        // 랙 손잡이를 마우스로 돌린 값 (9.0.23 `mt_set_bar`)
                        (b.dev[i].vol, b.dev[i].pan, b.dev[i].mute) =
                            (pv.midi_vol[i], pv.midi_pan[i], pv.midi_mute >> i & 1 != 0);
                    }
                    self.midi_follow();
                    self.midi_props(pv, usbio);
                    *status = tr(S::Changed);
                }
                // 시험음 (9.0.23 `mt_test`): 그 기계가 받는 첫 채널(리듬 채널 10 은 나중)에 0.9 초
                shell::propwin::PropEvent::MidiTest(i) => {
                    let ch = midi_bus_of!(self).and_then(|b| {
                        let d = b.devs().get(i)?;
                        let mut ch = None;
                        for c in 0..16u8 {
                            if d.rx_mask >> c & 1 != 0 {
                                ch = Some(c);
                                if c != 9 {
                                    break;
                                }
                            }
                        }
                        ch
                    });
                    self.midi_test_stop();
                    match ch {
                        None => {
                            self.disp.toast.f(S::MidiTestNoch, format_args!(""));
                            *status = tr(S::MidiTestNoch);
                        }
                        Some(ch) => {
                            let note = if ch == 9 { 38 } else { 60 };
                            if self.m.dev.midi_dev_send(i, &[0x90 | ch, note, 100]) {
                                self.midi.test =
                                    Some((i, ch, note, hal::time::tsc() + tsc_hz * 9 / 10));
                            } else {
                                self.disp.toast.f(S::MidiTestNone, format_args!(""));
                                *status = tr(S::MidiTestNone);
                            }
                        }
                    }
                }
                // 롬 · 음원 고르기 목록 열기 (9.0.23 `mt_dd_sel`): MT-32 는 `MidiSound\MT32` 의 롬을 새로 찾아 보임 (몇십 ms)
                shell::propwin::PropEvent::MidiRomOpen(i) => {
                    let (kind, opt) = midi_bus_of!(self)
                        .and_then(|b| b.devs().get(i).map(|d| (d.kind, d.opt)))
                        .unwrap_or((0, 0));
                    // 켤 때 알아 둔 것이 있으면 그것을 쓴다 — 목록을 열 때 USB 를 기다리지 않음 (2026-12-28: 열 때마다 수십 번 물어 MSX 가 섰음)
                    if kind == msx_core::mididev::MDK_MT32 && self.midi.mt_scan.is_none() {
                        if self.midi.mt_scan_buf.is_none() {
                            self.midi.mt_scan_buf =
                                hal::uefi::alloc_pages(t, shell::romsets::CTL_MAX, false);
                        }
                        if let Some(buf) = self.midi.mt_scan_buf.as_deref_mut() {
                            self.midi.mt_scan =
                                with_rom_io!(self.link.fwv, t, tsc_hz, usbio, set_scratch, |io| {
                                    shell::romsets::MtScan::scan(&mut io, &mut *buf)
                                });
                        }
                    }
                    let mut memo_off = shell::romsets::RomMemo::new(&mut []);
                    memo_off.full = true;
                    let memo = self.midi.rom_memo.as_ref().unwrap_or(&memo_off);
                    let pk = with_rom_io!(self.link.fwv, t, tsc_hz, usbio, set_scratch, |live| {
                        let mut io = shell::romsets::MemoPlay { io: &mut live, memo };
                        shell::romsets::build_pick(
                            &mut io,
                            self.midi.mt_scan.as_ref(),
                            i,
                            kind,
                            opt,
                            (
                                sf_name_of!(self.midi),
                                self.cur.gs_sound_font().unwrap_or(""),
                            ),
                            self.cur.mt_rom(),
                            self.cur.sc55_set.unwrap_or(0),
                        )
                    });
                    let pk = pk.map(|mut pk| {
                        // 이 PC 의 코어로 못 돌릴 GS 기종 줄은 흐리게 (2026-12-12)
                        if let Some(b) = midi_bus_of!(self) {
                            let w = shell::midiguard::workers_of(self.m.dev.ext.fork.0);
                            for it in pk.items[..pk.n].iter_mut() {
                                if let shell::propwin::PickAct::Sc55Set(n) = it.act {
                                    it.block = shell::midiguard::check_bus(b, w, n, Some(i), msx_core::mididev::MDK_GS, 0).map_or(0, |x| x.code());
                                }
                            }
                        }
                        pk
                    });
                    match pk {
                        Some(pk) if kind != 0 => win.open_pick(pk),
                        _ => *status = tr(S::MidiRomBad),
                    }
                    self.midi_props(pv, usbio);
                }
                // 롬 · 음원을 골랐다: 기계 설정·설정 파일에 넣고, 다른 롬·SoundFont 면 이미 읽은 것을 비우고 다시 읽는다 (읽기는 여러 프레임에 나눠 — 멈추지 않음)
                // 이 PC 의 코어로는 못 돌리는 줄을 고름: 까닭만 알림 (목록은 열린 채, 2026-12-12)
                shell::propwin::PropEvent::MidiBlocked(code) => {
                    if let (Some(b), Some(it)) = (shell::midiguard::Block::from_code(code), win.take_chosen()) {
                        let name = it.label.as_str();
                        let name = name.split("  (").next().unwrap_or(name);
                        self.disp.toast.f(b.text(), format_args!("{name}"));
                        *status = tr(b.text());
                    }
                }
                shell::propwin::PropEvent::MidiRomPicked(i) => {
                    use shell::propwin::PickAct;
                    let Some(it) = win.take_chosen() else {
                        continue;
                    };
                    if matches!(it.act, PickAct::Sc55Set(_)) && self.gs_rom_other(Some(i)) {
                        self.gs_rom_refuse(status);
                        continue;
                    }
                    let mut reload_mt = false;
                    let mut reload_sc = None; // 바꾸기 전 GS 기종
                    // 롬으로 기종이 바뀌면(예: SC-55 → SC-88, MT-32 → CM-32L) 새 기종의 기록을 되살린다 (2026-12-12)
                    let before = midi_bus_of!(self).filter(|b| i < b.n).map(|b| shell::midicfg::MidiCfg::model_key(&b.dev[i], self.cur.sc55_set.unwrap_or(0)));
                    let opt_before = midi_bus_of!(self).filter(|b| i < b.n).map(|b| b.dev[i].opt);
                    let ok = match it.act {
                        PickAct::Fm => {
                            if let Some(b) = midi_bus_of!(self) {
                                b.dev[i].opt = 1;
                            }
                            true
                        }
                        // GS 기계의 SoundFont: GM 음원과 같은 파일(이름을 비움, 칸 1 을 내림) / 따로 고른 파일 (9.0.23 `mt_dd_apply` 302·303)
                        PickAct::GsSame | PickAct::GsSf => {
                            let nm = if it.act == PickAct::GsSf
                                && it.a.as_str() != sf_name_of!(self.midi)
                            {
                                it.a.as_str()
                            } else {
                                ""
                            };
                            if self.cur.gs_sound_font().unwrap_or("") != nm {
                                self.cur.set_gs_sound_font(nm);
                                self.midi.assets.forget_gs();
                                self.m.dev.midi_home();
                                if nm.is_empty()
                                    && let Some(g) = self.m.dev.ext.synth.gm.as_deref_mut()
                                {
                                    g.unload_sf2(1);
                                }
                            }
                            if let Some(b) = midi_bus_of!(self) {
                                b.dev[i].opt = 1;
                            }
                            true
                        }
                        PickAct::Sf => {
                            let nm = it.a.as_str();
                            if nm != sf_name_of!(self.midi) && nm.len() <= self.midi.sf_buf.len() {
                                self.midi.sf_len = nm.len();
                                self.midi.sf_buf[..self.midi.sf_len].copy_from_slice(nm.as_bytes());
                                self.cur.set_sound_font(nm);
                                self.midi.assets.forget_sf(); // 다른 파일: 읽어 둔 것을 잊고 새로 읽음
                            }
                            if let Some(b) = midi_bus_of!(self) {
                                b.dev[i].opt = 0;
                            }
                            true
                        }
                        PickAct::Sc55Set(n) => {
                            let old = self.cur.sc55_set.unwrap_or(0);
                            reload_sc = (old != n).then_some(old);
                            self.cur.sc55_set = Some(n);
                            if let Some(b) = midi_bus_of!(self) {
                                b.dev[i].opt = 0;
                            }
                            true
                        }
                        PickAct::MtAuto | PickAct::MtSet => {
                            let (a, b2) = if it.act == PickAct::MtSet {
                                (it.a.as_str(), it.b.as_str())
                            } else {
                                ("", "")
                            };
                            reload_mt = self.cur.mt_rom() != (a, b2);
                            let set = self.cur.set_mt_rom(a, b2);
                            // 롬 이름을 못 넣었으면 기계 설정도 그대로 둔다 (표시와 롬이 어긋나지 않게)
                            if set
                                && it.act == PickAct::MtSet
                                && let Some(b) = midi_bus_of!(self)
                            {
                                b.dev[i].opt = it.opt; // 0 MT-32 · 1 CM-32L · 2 CM-64
                            }
                            set
                        }
                        // 안내 줄, 그리고 속성 창이 스스로 처리하는 5100·5101·5104 항목(여기로 오지 않음)
                        PickAct::Info
                        | PickAct::Plug(_)
                        | PickAct::PlugModel(_)
                        | PickAct::Jack(_)
                        | PickAct::ChAll
                        | PickAct::ChDefault
                        | PickAct::InOff
                        | PickAct::In(_)
                        | PickAct::Engine(_) => false,
                    };
                    if !ok {
                        *status = tr(S::MidiRomBad);
                    } else {
                        // 다른 롬을 골랐으면 열려 있던 엔진은 닫아 기계에서 뺌
                        // (엔진 메모리는 되돌려 받을 길이 없어 — 기계 쪽 빌림 수명이 `'static` 이 아님 — 닫기만 하고 다음 읽기가 새로 잡음)
                        self.m.dev.midi_home();
                        if reload_mt && let Some(e) = self.m.dev.ext.synth.mt32.take() {
                            e.close();
                        }
                        if let Some(old) = reload_sc {
                            self.gs_stash(old);
                        }
                        self.midi_test_stop();
                        let set = self.cur.sc55_set.unwrap_or(0);
                        if let Some(b) = midi_bus_of!(self)
                            && i < b.n
                            && before != Some(shell::midicfg::MidiCfg::model_key(&b.dev[i], set))
                            && !self.cur.midi.recall(&mut b.dev[i], set)
                            && b.dev[i].kind == msx_core::mididev::MDK_MT32
                        {
                            // 처음 쓰는 기종: 받는 채널 기본을 그 기종 것으로 (CM-64 는 PCM 쪽 11~16 까지, 그 밖은 실기 기본 2~10)
                            let d = &mut b.dev[i];
                            match (opt_before, d.opt, d.rx_mask) {
                                (Some(o), 2, 0x03FE) if o != 2 => d.rx_mask = 0xFFFE,
                                (Some(2), o, 0xFFFE) if o != 2 => d.rx_mask = 0x03FE,
                                _ => {}
                            }
                        }
                        self.midi_follow();
                        self.midi_refresh(t);
                        pv.midi_synth = self.midi.synth;
                        self.midi_props(pv, usbio);
                        *status = tr(S::MidiRomChanged);
                    }
                }
                // 공간 음향·MT-32 소리 (9.0.23 `fx_apply` + `settings_changed`): 바로 음원에 넣고 설정에 남김
                shell::propwin::PropEvent::MidiFx => {
                    self.cur.set_midi_fx(pv.fx);
                    self.m.dev.set_midi_fx(pv.fx);
                    *status = tr(S::PrFxChanged);
                }
                // MIDI 입력 장치 (9.0.23 `mt_dd_apply` 5104): 설정에 남기면 다음 프레임부터 그 단자로 받음
                shell::propwin::PropEvent::MidiIn => {
                    self.cur.midi_in = Some(pv.midi_in);
                    self.cur.midi_in_port = Some(pv.midi_in_port);
                    *status = tr(S::PrMidiInChanged);
                }
                // MIDI OUT 단자 스위치: 그 단자의 바이트만 기계로 나누는 입구에서 거름 (MSX 실행·소리 계산에는 손대지 않음)
                shell::propwin::PropEvent::MidiJackSet(jack, on) => {
                    self.m.dev.set_midi_jack(jack, on);
                    // 설정 파일에도 (다시 켜면 그대로 — 2026-12-12, 전에는 저장 안 됨)
                    self.cur.midi.jack_off = Some((0..3u8).fold(0, |a, j| a | u8::from(!self.m.dev.midi_jack_on(j)) << j));
                    self.midi_props(pv, usbio);
                    *status = tr(S::Changed);
                }
                shell::propwin::PropEvent::Close => *done = true,
                shell::propwin::PropEvent::Locked => {
                    self.disp.toast.f(S::ExpandLocked, format_args!(""))
                }
                shell::propwin::PropEvent::None => {}
            }
        }
    }
}

/// 부팅 화면 묶음 — GOP 고르기·모드·뒤 버퍼·화면 효과·상태 아이콘·WC 직접 복사 여부 (`main_loop` 앞쪽을 옮긴 것)
/// 실기의 화면 읽기
struct VsBeam(hal::uefi::vsync::Source);

impl shell::vsync::Beam for VsBeam {
    fn now(&mut self) -> u64 {
        hal::time::tsc()
    }
    fn line(&mut self) -> Option<u32> {
        self.0.line()
    }
    fn retrace(&mut self) -> bool {
        self.0.retrace()
    }
}

type VsyncNow = shell::vsync::VSync<VsBeam>;

/// 화면 맞추기에 쓸 신호를 찾는다 (9.0.23 `vs_probe`). 후보마다 주기를 재 보고 40~100 Hz 로 도는 첫 것
fn vsync_find(t: &BspToken, tsc_hz: u64) -> Option<VsyncNow> {
    let mut cand = [None; 16];
    let mut gpu = (0, 0);
    let n = hal::uefi::vsync::candidates(t, &mut cand, &mut gpu);
    for src in cand[..n].iter().flatten() {
        if let Some(v) = shell::vsync::VSync::probe(VsBeam(*src), tsc_hz) {
            bootlog::diag_note(format_args!(
                "vsync: {} {}.{:02} Hz, {} lines (gpu {:04X}:{:04X})",
                src.name(),
                v.hz100() / 100,
                v.hz100() % 100,
                v.vmax() + 1,
                gpu.0,
                gpu.1
            ));
            return Some(v);
        }
    }
    bootlog::diag_note(format_args!(
        "vsync: off — no scanline signal among {n} candidates (gpu {:04X}:{:04X})",
        gpu.0, gpu.1
    ));
    None
}

struct BootScreen {
    gop: Gop,
    /// 화면 맞추기 (못 찾으면 None)
    vsync: Option<VsyncNow>,
    mn: hal::uefi::gop::ModeNow,
    back: &'static mut [u32],
    scr: Screen,
    video: shell::fx::Video,
    icons: shell::status::Status,
    wc_pages: u32,
    direct: bool,
    blt_us: u64,
    copy_us: u64,
    mm_w: u32,
    mm_h: u32,
    /// 속성 창 "화면 출력 장치" 의 고를 수 (다음 부팅부터)
    vid_outs: u8,
}

/// 모든 장치 연결 → GOP 목록·고르기·모드 → 뒤 버퍼 → 화면 효과·아이콘 → WC·직접 복사 판단을 한다. 그래픽 출력이 없거나 뒤 버퍼를 못 잡으면 `None`.
fn boot_screen(t: &BspToken, ini: &Settings, tsc_hz: u64) -> Option<BootScreen> {
    bootlog::diag_stage("connect.all");
    titleboot::hold(); // 화면 장치가 바뀔 수 있는 구간 — 아래 `screen_changed` 까지 타이틀을 그리지 않는다
    hal::uefi::connect_all(t);
    bootlog::diag_stage("gop.list");
    let mut gl: [Option<Gop>; 8] = [None; 8];
    let ng = Gop::locate_all(t, &mut gl);
    // 같은 화면 메모리를 가리키는 손잡이는 목록에서 한 번만 (9.0.23 vo_scan)
    let mut uniq: [Option<Gop>; 8] = [None; 8];
    let mut nu = 0;
    for g in gl[..ng].iter().flatten() {
        if uniq[..nu].iter().flatten().any(|u| u.same_fb(g)) {
            continue;
        }
        uniq[nu] = Some(*g);
        nu += 1;
    }
    for (i, g) in uniq[..nu].iter().flatten().enumerate() {
        let m = g.now();
        bootlog::diag_note(format_args!(
            "gop[{i}]: {}x{} stride {} fb {:#x} ({} modes)",
            m.w,
            m.h,
            m.stride,
            m.fb_base,
            g.max_mode()
        ));
    }
    // 고르기: INI `VideoOut=번호` (9.0.23 이름, 0 = 첫째·기본). 번호가 목록 밖이면 첫째.
    let want = ini.video_out.map_or(0, usize::from);
    let pick = if want < nu {
        want
    } else {
        if nu > 0 {
            bootlog::diag_warn(format_args!(
                "VideoOut={want} but only {nu} graphics output(s) found - using #0"
            ));
        }
        0
    };
    let Some(gop) = uniq[pick].or_else(|| Gop::locate(t)) else {
        say(t, format_args!("no graphics output (GOP)\n"));
        bootlog::diag_warn(format_args!(
            "no graphics output (GOP) found - cannot show anything"
        ));
        bootlog::hold_warnings(t, 30);
        return None;
    };
    bootlog::diag_note(format_args!(
        "gop: using #{pick} of {nu} candidate(s) (VideoOut={want})"
    ));
    let vid_outs = nu.clamp(1, 255) as u8; // 속성 창 "화면 출력 장치" 의 고를 수 (다음 부팅부터)
    bootlog::diag_stage("gop.mode");
    let best = gop.pick_mode();
    if best != gop.now().mode && !gop.set_mode(t, best) {
        bootlog::diag_warn(format_args!(
            "GOP SetMode({best}) failed - keeping the current mode"
        ));
    }
    let mn = gop.now();
    bootlog::screen_changed(gop, mn); // 진행 표시를 이 GOP·모드로 옮김
    titleboot::screen_changed(t, gop, mn); // 타이틀도 이 화면에 맞춰 다시
    bootlog::diag_note(format_args!(
        "mode {}x{} #{} fb {:#x}",
        mn.w, mn.h, mn.mode, mn.fb_base
    ));
    let (mm_w, mm_h) = hal::uefi::gop::edid_mm(t);
    let Some(back) = hal::uefi::alloc_u32(t, (mn.w * mn.h) as usize, false) else {
        say(t, format_args!("cannot allocate back buffer\n"));
        return None;
    };
    let mut scr = Screen::new(mn.w, mn.h, mn.bgr, mm_w, mm_h);
    // 화면 효과 설정 (UI-3: INI 의 Monitor·Scanlines·MonitorEmu2·Fx*·Aspect·Bright… — 9.0.23 와 같은 이름·범위). 번짐·잔상·잡음·모니터 흉내용 버퍼(줄 RGB + 잔상)는 따로 잡는다.
    let video = shell::fx::Video::from_cfg(&ini.video);
    match hal::uefi::alloc_u32(t, shell::fx::EMU_WORDS, false) {
        Some(fm) => {
            fm.fill(0);
            scr.set_fx_mem(fm);
        }
        None => say(
            t,
            format_args!(
                "screen effects: cannot allocate the emulation buffer (blur/glow/noise/monitor emulation off)\n"
            ),
        ),
    }
    scr.set_video(video);
    // 옆 패널 상태 아이콘 (UI-3, 9.0.23 U-16): `IconsAlways`=1 이면 3 초 제한 없이 계속 보임, F6 으로 보이기 → 계속 보이기 → 숨기기
    let mut icons = shell::status::Status::new(ini.video.icons_always == Some(true));
    icons.off = ini.hide_icons == Some(true); // 9.0.23 `HideIcons` (F6 의 숨기기)
    // 화면 메모리 WC + Blt 가 느린 PC 는 직접 복사 (9.0.23 3.5.5: 전체 화면 Blt 가 3 ms 넘고 직접 복사가 그 절반 아래일 때만).
    // 실기 2(11-24): 펌웨어 Blt 전체 화면 약 55 ms → 여백을 다시 칠하는 프레임마다 소리 끊김.
    bootlog::diag_stage_risky("wc.setup");
    let wc_pages = if bootlog::skip(bootlog::SKIP_WC) {
        bootlog::diag_note(format_args!(
            "write-combining skipped (safe mode: the last boot stopped here) - using Blt"
        ));
        0
    } else {
        // UEFI 공식 길 먼저(PciRootBridgeIo.SetAttributes WRITE_COMBINE — 펌웨어가 MTRR·페이지 표를 맞춤). 안 되면 기존 길만. 실기 효과는 Blt 시간으로 확인.
        let official = hal::uefi::fb_wc_official(t, mn.fb_base, mn.fb_size as u64);
        // 전후 캐시 형식 (시험판 전용 진단)
        let _ = official;
        hal::uefi::pat_setup_wc(t);
        hal::uefi::set_mem_type(t, mn.fb_base, mn.fb_size as u64, 0x08)
    };
    bootlog::diag_stage("gop.blt");
    let can_direct = mn.fb_base != 0
        && wc_pages > 0
        && u64::from(mn.stride) * 4 * u64::from(mn.h) <= mn.fb_size as u64;
    let (mut t_blt, mut t_copy) = (u64::MAX, u64::MAX);
    for _ in 0..3 {
        let a = hal::time::tsc();
        gop.blt(t, back, mn.w, (0, 0, mn.w, mn.h));
        let b = hal::time::tsc();
        t_blt = t_blt.min(b - a);
        if can_direct {
            hal::uefi::gop::direct_copy(&mn, back, mn.w, (0, 0, mn.w, mn.h));
            t_copy = t_copy.min(hal::time::tsc() - b);
        }
    }
    // 시험용 빌드 선택 force-direct = 9.0.23 FORCE_DIRECT (WC 가 되면 늘 직접 복사)
    let direct = can_direct
        && (false
            || (t_blt > tsc_hz / 1000 * 3 && t_copy.saturating_mul(2) < t_blt));
    let tick_us = |x: u64| {
        if x == u64::MAX {
            0
        } else {
            x * 1_000_000 / tsc_hz
        }
    };
    let (blt_us, copy_us) = (tick_us(t_blt), tick_us(t_copy));
    bootlog::diag_stage("vsync");
    let vsync = vsync_find(t, tsc_hz);
    Some(BootScreen {
        gop,
        vsync,
        mn,
        back,
        scr,
        video,
        icons,
        wc_pages,
        direct,
        blt_us,
        copy_us,
        mm_w,
        mm_h,
        vid_outs,
    })
}

/// 기계 만들기 — 기계 메모리(arena)를 잡아 `msx::build` 로 기계를 만들고, 일꾼 코어가 있으면 `fork` 를 빌려 준다 (`main_loop` 앞쪽을 옮긴 것). 메모리를 못 잡으면 알리고 None.
/// `fork` 는 호출하는 쪽이 쥐고 있어 기계가 그것을 빌려도 빌림이 함수 밖으로 새지 않는다. `cart_extra` = 카트리지 필요량 + 빈 플래시 카트리지 몫
fn boot_machine_build<'a>(
    t: &BspToken,
    spec: &Spec<'_>,
    cart_extra: usize,
    fork: &'a PoolFork<'a>,
    join_ok: bool,
) -> Option<msx_core::machine::Machine<'a, msx::Msx<'a, ()>>> {
    let Some(arena) = hal::uefi::alloc_pages(
        t,
        spec.arena_bytes(cart_extra + msx::RUNTIME_CART_SPARE),
        false,
    ) else {
        say(t, format_args!("cannot allocate machine memory\n"));
        return None;
    };
    let mut m = msx::build(spec, arena, ());
    // 일꾼 코어가 있으면 MIDI 합성 같은 무거운 일을 거기에 맡긴다 (결과는 같음, `PoolFork`)
    if join_ok {
        m.dev.ext.fork = msx_core::msx::ForkRef(Some(fork));
    }
    Some(m)
}

/// 기계 타입 (`boot_machine_build` 가 돌려주는 것) — 롬·장치 꽂기 함수들이 빌려 쓴다
type BootM<'a> = msx_core::machine::Machine<'a, msx::Msx<'a, ()>>;

/// 롬·장치 꽂기 1 — MoonSound 웨이브 램과 MSX-AUDIO(Y8950) 칩 메모리 (`main_loop` 앞쪽을 옮긴 것, 꽂는 순서 그대로)
fn boot_dev_audio(
    t: &BspToken,
    m: &mut BootM<'_>,
    spec: &Spec<'_>,
    ini: &Settings,
    music: bool,
    moon_rom: &mut Option<&'static mut [u8]>,
) {
    // MoonSound: 웨이브 롬이 읽혔으면 웨이브 램(2 MiB)을 잡아 끼운다(롬이 없으면 켜지지 않음 — 9.0.23 과 같음)
    if let Some(rom) = moon_rom.take() {
        if let Some(ram) = hal::uefi::alloc_pages(t, msx_core::opl4::RAM_SIZE, false) {
            ram.fill(0);
            let (rom_len, ram_len) = (rom.len(), ram.len());
            m.dev.ext.moon.moon_rom = rom;
            m.dev.ext.moon.moon_ram = Some(ram);
            note(
                t,
                format_args!(
                    "MoonSound: wave ROM {rom_len} bytes, wave RAM {ram_len} bytes
"
                ),
            );
        } else {
            say(
                t,
                format_args!(
                    "MoonSound: cannot allocate wave RAM
"
                ),
            );
        }
    } else if spec.prof.moonsound {
        say(
            t,
            format_args!(
                "MoonSound: wave ROM not found ({}) - left out
",
                spec.prof.ms_rom
            ),
        );
    }
    // MSX-AUDIO(Y8950): 칩이 512 KiB(ADPCM 메모리)라 따로 잡은 메모리에 만들어 빌려 준다. 기종 내장(자리 0)에 Music Module 을 더 꽂으면
    // Music Module 은 둘째 자리(C2h·C3h)라 칩 하나를 더 잡는다
    let ma_n = if spec.prof.y8950 && music {
        2
    } else {
        usize::from(
            spec.prof.y8950
                || music
                || ini.cart_special[0] == Some(settings::special_code(settings::CA1_KIND)),
        )
    };
    for seat in m.dev.ext.msx_audio.iter_mut().take(ma_n) {
        if let Some(mem) =
            hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::opl::Opl>(), false)
        {
            // mem 은 방금 받은 우리 전용 메모리(페이지 정렬, 크기 충분, 부팅 동안 살아 있음) — 한 번만 놓는다
            seat.opl =
                hal::place::place(mem, msx_core::opl::Opl::new(3_579_545, 3_579_545 / 72)).ok();
        } else {
            say(
                t,
                format_args!(
                    "MSX-AUDIO: cannot allocate chip memory
"
                ),
            );
        }
    }
}

/// 롬·장치 꽂기 2 — 시험용 카트리지(시험판 전용)를 슬롯 A 에 꽂는다: (경로, 길이, 매퍼 또는 못 쓰는 이유)
fn boot_dev_cart_a<'a>(
    m: &mut BootM<'a>,
    t: &BspToken,
    cur: &mut Settings,
    cart: Option<(&str, usize, Result<Mapper, &str>)>,
    buf: &[u8],
) {
    match cart {
        Some((path, n, Ok(mp))) if msx::insert_cart(m, 0, &buf[..n], mp) => {
            say(
                t,
                format_args!("test cart: {path} ({n} bytes, {})\n", mp.name()),
            );
            cur.recent.add(0, path, ""); // 최근 파일 (9.0.23 `recent_add(0, …)`)
        }
        Some((path, n, Ok(_))) => say(
            t,
            format_args!("test cart: {path} ({n} bytes) not inserted\n"),
        ),
        Some((path, n, Err(name))) => {
            say(
                t,
                format_args!("test cart: {path} ({n} bytes) mapper {name} not supported yet\n"),
            );
        }
        None => {}
    }
}

/// 롬·장치 꽂기 3 — FM Towns 음원·VGM 서비스·V9968 의 Geo3D·Gfx9000 (슬롯 B 에 Gfx9000 롬)
fn boot_dev_video(
    t: &BspToken,
    m: &mut BootM<'_>,
    scr: &mut Screen,
    mixer: &mut Mixer,
    fm_towns: bool,
    gfx9000: bool,
) {
    // FM Towns 음원 (YM2612 + RF5C68, MSX 포트 18h~1Dh): 칩 RAM 64 KB 가 든 장치 상태라 따로 잡은 메모리에 만들어 빌려 준다.
    // 켜면 turbo R PCM 채널은 음소거 (9.0.23 `snd_fmt_apply` 의 교차 — VGMPlay 가 YM2612 DAC 를 PCM 포트로 보내므로 PCM 을 꺼도 DAC 소리는 남음)
    if fm_towns {
        if let Some(mem) =
            hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::fmtchip::FmtDev>(), false)
        {
            // mem 은 방금 받은 우리 전용 메모리(페이지 정렬, 크기 충분, 부팅 동안 살아 있음) — 한 번만 놓는다
            msx::enable_fmtown(
                m,
                hal::place::place(mem, msx_core::fmtchip::FmtDev::new()).ok(),
            );
            mixer.mute[Ch::Pcm as usize] = true;
            apply_mix(&mut m.dev, mixer);
            note(
                t,
                format_args!("FM Towns (YM2612 + RF5C68): ports 18h-1Dh (PCM channel muted)\n"),
            );
        } else {
            say(t, format_args!("FM Towns: cannot allocate memory\n"));
        }
    }
    // VGM 서비스 (포트 1Eh·1Fh, 9.0.23 은 늘 있음): X86VGM 플레이어가 곡(.vgm/.vgz)을 올리면 본체가 풀어 두는 곡 파일 버퍼 — 올림 8 MiB + 푼 곡 16 MiB + RF5C68 뱅크 1 MiB 를 따로 잡은 메모리에 만들어 빌려 준다.
    // 하나라도 못 잡으면 서비스만 빼고 계속(포트가 닫힘)
    if let (Some(inb), Some(outb), Some(rfd), Some(hp)) = (
        hal::uefi::alloc_pages(t, msx_core::vgmbuf::IN_CAP, false),
        hal::uefi::alloc_pages(t, msx_core::vgmbuf::OUT_CAP, false),
        hal::uefi::alloc_pages(t, msx_core::vgmbuf::RFD_CAP, false),
        hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::vgmbuf::VgmBuf>(), false),
    ) {
        // hp 는 방금 받은 우리 전용 메모리(페이지 정렬, 크기 충분, 부팅 동안 살아 있음) — 한 번만 놓는다
        msx::enable_vgmsvc(
            m,
            hal::place::place(hp, msx_core::vgmbuf::VgmBuf::new(inb, outb, rfd)).ok(),
        );
        note(
            t,
            format_args!("VGM service: ports 1Eh-1Fh (song buffer 8 + 16 MiB)\n"),
        );
    } else {
        say(
            t,
            format_args!("VGM service: cannot allocate memory - left out\n"),
        );
    }
    // V9968 (MSX2++ VDP): 본체 VDP 종류는 기계를 만들 때 정해졌다(옵션>화면>VDP 종류 `VdpKind` — `Spec::vdp_choice`, 위쪽 VRAM 128 KiB 도 그때 같이 잡음).
    // V9968 로 정해졌으면 Geo3D (3D 기하 코프로세서, 포트 9Dh·9Fh, 74 KiB)도 같이 켠다 — 따로 잡은 메모리에 만들어 빌려 준다
    if m.dev.video.vdp.v9968 {
        if let Some(mem) =
            hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::geo3d::Geo3d>(), false)
        {
            // mem 은 방금 받은 우리 전용 메모리(페이지 정렬, 크기 충분, 부팅 동안 살아 있음) — 한 번만 놓는다
            msx::enable_geo3d(
                m,
                hal::place::place(mem, msx_core::geo3d::Geo3d::new()).ok(),
            );
            note(
                t,
                format_args!("V9968 (MSX2++ VDP): built-in, port 9Ch, 256 KiB VRAM + Geo3D ports 9Dh/9Fh\n"),
            );
        } else {
            say(t, format_args!("Geo3D: cannot allocate memory\n"));
        }
    }
    // Gfx9000 (V9990): 슬롯 B 에 FFh 16 KiB 카트리지 + 포트 60h~6Fh (9.0.23 `v9_cart_insert`). VRAM·출력 버퍼와 화면 그림자는 따로 잡은 메모리
    if gfx9000 {
        match (
            hal::uefi::alloc_pages(t, msx_core::v9990::MEM_BYTES, false),
            hal::uefi::alloc_pages(t, msx_core::v9990::FB_BYTES, false),
        ) {
            (Some(mem), Some(sh))
                if msx::insert_cart(m, 1, &[0xFF; GFX9000_ROM], Mapper::Plain) =>
            {
                msx::enable_v9990(m, Some(mem));
                sh.fill(0);
                scr.set_v9_shadow(sh);
                note(t, format_args!("Gfx9000 (V9990): slot B, ports 60h-6Fh\n"));
            }
            (Some(_), Some(_)) => say(
                t,
                format_args!("Gfx9000 (V9990): this machine has no slot B - left out\n"),
            ),
            _ => say(t, format_args!("Gfx9000 (V9990): cannot allocate memory\n")),
        }
    }
}

/// 슬롯 A 에 꽂는 특수 카트리지 켜짐 값과 롬 (Music Module·HBI-55·RS-232C·SCSI)
struct BootSlotA {
    music: bool,
    hbi55: bool,
    rs232: bool,
    scsi: Option<u8>,
    music_rom: Option<&'static mut [u8]>,
    gouda_rom: Option<&'static mut [u8]>,
    /// 슬롯 A 에 이미 카트리지를 골랐나
    has_cart: bool,
}

/// 롬·장치 꽂기 4 — Music Module → HBI-55·RS-232C → SCSI 카트리지 (슬롯 A, 꽂는 순서 그대로)
fn boot_dev_slot_a<'a>(
    t: &BspToken,
    m: &mut BootM<'a>,
    specials: &mut shell::cartctl::Specials<'a>,
    a: BootSlotA,
) {
    let BootSlotA {
        music,
        hbi55,
        rs232,
        scsi,
        mut music_rom,
        mut gouda_rom,
        has_cart,
    } = a;
    // Philips NMS-1205 Music Module: 슬롯 A 에 롬(없으면 빈 16 KiB) + MSX-AUDIO(Y8950) + MIDI IN/OUT(MC6850)
    if music {
        let nm = "Music Module NMS-1205 (MSX-AUDIO + MIDI)";
        let blank = [0xFFu8; SLOT_A_SPECIAL_ROM];
        let rom: &[u8] = music_rom.take().map_or(&blank[..], |r| &*r);
        if has_cart {
            say(
                t,
                format_args!("{nm}: slot A already has a cartridge - left out\n"),
            );
        } else if msx::audio_seat_for(&m.dev, 0)
            .is_none_or(|k| m.dev.ext.msx_audio[k].opl.is_none())
        {
            say(
                t,
                format_args!("{nm}: cannot allocate the Y8950 memory - left out\n"),
            );
        } else if msx::insert_cart(m, 0, rom, Mapper::Plain) {
            msx::attach_audio(m, 0, true); // 칩·MC6850 은 슬롯 A 카트리지의 자리 (뽑으면 함께 꺼짐)
            specials.set(0, Some(25));
            note(
                t,
                format_args!(
                    "{nm}: slot A (ROM {} bytes, MSX-AUDIO ports C0h-C1h, MIDI ports 00h/01h/04h/05h)\n",
                    rom.len()
                ),
            );
        } else {
            say(
                t,
                format_args!("{nm}: this machine has no slot A - left out\n"),
            );
        }
    }

    // Sony HBI-55 / RS-232C: 슬롯 A 에 꽂는 특수 카트리지(롬 없음 — 빈 16 KiB 를 깔고 포트만 씀). 슬롯 A 에 이미 카트리지를 골랐으면 건너뜀
    if hbi55 || rs232 {
        let (mp, nm) = if hbi55 {
            (Mapper::Hbi55, "Sony HBI-55 (ports B0h-B3h, 4 KiB SRAM)")
        } else {
            (Mapper::Rs232, "RS-232C NMS1210 (ports 80h-87h)")
        };
        if has_cart {
            say(
                t,
                format_args!("{nm}: slot A already has a cartridge - left out\n"),
            );
        } else if msx::insert_cart(m, 0, &[0xFF; SLOT_A_SPECIAL_ROM], mp) {
            note(t, format_args!("{nm}: slot A\n"));
        } else {
            say(
                t,
                format_args!("{nm}: this machine has no slot A - left out\n"),
            );
        }
    }

    // SCSI 카트리지(슬롯 A): Gouda(롬 16 KiB = Novaxis, 포트 34h~36h) · MEGA-SCSI·WAVE-SCSI(SRAM 128~1024 KiB = 카트리지 버퍼, 처음엔 FFh).
    // 디스크는 아래 하드디스크 이미지 올리기에서 붙인다. 슬롯 A 에 이미 카트리지를 골랐으면 건너뜀
    if let Some((mp, n)) = scsi.and_then(scsi_cart_spec) {
        let nm = settings::scsi_name(scsi.unwrap_or(0));
        if has_cart {
            say(
                t,
                format_args!("{nm}: slot A already has a cartridge - left out\n"),
            );
        } else if mp == Mapper::Gouda {
            let rom_file = gouda_rom.take();
            let found = rom_file.is_some();
            let mut blank = [0xFFu8; SLOT_A_SPECIAL_ROM];
            let rom: &mut [u8] = match rom_file {
                Some(r) if r.len() == SLOT_A_SPECIAL_ROM => r,
                Some(r) => {
                    say(
                        t,
                        format_args!(
                            "{nm}: NOVAXIS.rom is {} bytes (needs 16384) - using a blank ROM\n",
                            r.len()
                        ),
                    );
                    &mut blank[..]
                }
                None => &mut blank[..],
            };
            shell::scsihd::patch_novaxis(rom);
            if msx::insert_cart(m, 0, rom, mp) {
                note(
                    t,
                    format_args!(
                        "{nm}: slot A (ports 34h-36h, ROM {})\n",
                        if found {
                            "Machines\\Shared Roms\\NOVAXIS.rom"
                        } else {
                            "NOVAXIS.rom not found: blank 16 KiB 0xFF"
                        }
                    ),
                );
            } else {
                say(
                    t,
                    format_args!("{nm}: this machine has no slot A - left out\n"),
                );
            }
        } else {
            // SRAM 은 처음에 FFh (9.0.23 `memset(cart_buf, 0xFF, size)`): FFh 로 채운 임시 버퍼(최대 1 MiB, 돌려주지 않음)를 `insert_cart` 가 영역(`cart_bytes`)으로 복사한다
            match hal::uefi::alloc_pages(t, n, false) {
                Some(buf) => {
                    buf.fill(0xFF);
                    if msx::insert_cart(m, 0, &buf[..], mp) {
                        note(
                            t,
                            format_args!(
                                "{nm}: slot A (SRAM {} KiB, ASCII8-style banks 6000h-7800h, SPC window in banks 40h-7Fh)\n",
                                n >> 10
                            ),
                        );
                    } else {
                        say(
                            t,
                            format_args!("{nm}: this machine has no slot A - left out\n"),
                        );
                    }
                }
                None => say(
                    t,
                    format_args!("{nm}: cannot allocate the SRAM buffer - left out\n"),
                ),
            }
        }
    }
}

/// 롬·장치 꽂기 5 — X86 Multimedia 카트리지 (슬롯 A). USB 직접 접근 장치가 켜졌으면 true (`mm_usb_on`)
fn boot_dev_mmedia(
    t: &BspToken,
    m: &mut BootM<'_>,
    spec: &Spec<'_>,
    ini: &Settings,
    mm_rom: &mut Option<&'static mut [u8]>,
    mmedia_cart: bool,
    has_cart: bool,
) -> bool {
    let pr = &spec.prof;
    // X86 Multimedia 카트리지(슬롯 A, 소리 포트 2Ch~2Fh): 롬은 내장 263 바이트 + FFh. 소리 장치(FIFO 64 KB·해독기·PCM 고리, 약 330 KB)는 따로 잡은 메모리에 빌려 준다.
    // C-BIOS 는 INIT 가 돌아오기만 하는 롬을 끝없이 되풀이해 찾으므로 "AB" 머리를 지워 롬으로 안 보이게 한다(9.0.23 `x86_rom_mute_for_cbios`). 영상(24h~27h)·USB 직접 접근은 아직 없음.
    let mut mm_usb_on = false;
    if mmedia_cart {
        let nm = "X86 Multimedia cartridge (sound ports 2Ch-2Fh)";
        if has_cart {
            say(
                t,
                format_args!(
                    "{nm}: slot A already has a cartridge - left out
"
                ),
            );
        } else {
            let rom_file = mm_rom.take();
            let from_file = rom_file.is_some();
            let rom = mm_rom_image(rom_file.as_deref(), pr.id);
            if msx::insert_cart(m, 0, &rom, Mapper::Mmedia) {
                match mm_attach(t, m, ini) {
                    Some(mp4) => {
                        mm_usb_on = true;
                        note(t, format_args!("{nm}: slot A (ROM {}, sound MP3 -> mixer MMX; video MV2/MV5/MV8/MVC, {mp4})
", if from_file { "Machines\\Shared Roms\\X86-Multimedia.rom" } else { "built-in" }));
                    }
                    None => say(
                        t,
                        format_args!(
                            "{nm}: cannot allocate the sound memory - left out
"
                        ),
                    ),
                }
            } else {
                say(
                    t,
                    format_args!(
                        "{nm}: this machine has no slot A - left out
"
                    ),
                );
            }
        }
    }

    mm_usb_on
}

/// X86 Multimedia 롬 16 KiB: 파일이 있으면 그것, 없으면 내장 롬. C-BIOS 는 INIT 가 돌아오기만 하는 롬을 끝없이 되풀이해 찾으므로 내장 롬의 "AB" 머리를 지움
fn mm_rom_image(file: Option<&[u8]>, machine_id: &str) -> [u8; SLOT_A_SPECIAL_ROM] {
    let mut rom = [0xFFu8; SLOT_A_SPECIAL_ROM];
    match file.filter(|r| r.len() >= SLOT_A_SPECIAL_ROM) {
        Some(r) => rom.copy_from_slice(&r[..SLOT_A_SPECIAL_ROM]),
        None => {
            let n = MM_ROM.len().min(SLOT_A_SPECIAL_ROM);
            rom[..n].copy_from_slice(&MM_ROM[..n]);
            if machine_id
                .as_bytes()
                .windows(6)
                .any(|w| w.eq_ignore_ascii_case(b"C-BIOS"))
            {
                rom[0] = 0xFF;
                rom[1] = 0xFF;
            }
        }
    }
    rom
}

/// X86 Multimedia 의 장치(소리·USB 직접 접근·영상·MP4)를 단다 — 부팅과 실행 중 꽂기가 같이 씀. 메모리를 못 잡으면 `None`, 아니면 MP4 안내 글.
/// 한 번 단 것은 카트리지를 빼도 남고(포트는 카트리지가 있을 때만 보임) 다시 잡지 않는다
fn mm_attach<'a, O: msx::IoObserver>(
    t: &BspToken,
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, O>>,
    ini: &Settings,
) -> Option<&'static str> {
    let mem = hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::mvsnd::MvSnd>(), false)?;
    let umem = hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::mmusb::MmUsb>(), false)?;
    let vmem = hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::mmvid::MmVid>(), false)?;
    let p = mem.as_mut_ptr().cast::<msx_core::mvsnd::MvSnd>();
    // SAFETY: mem 은 방금 받은 0 으로 채운 우리 전용 메모리(4 KiB 정렬, 크기 충분, 끝까지 살아 있음)이고 한 번만 쓴다. `MvSnd` 의 필드는 정수·부동소수점·배열·bool 뿐이라
    // 0 바이트가 유효한 값이고(전원 투입 상태는 `enable_mmedia` 가 `reset` 으로 맞춤), 값으로 만들면 330 KB 가 스택을 지나므로 이 길로 한다.
    let up = umem.as_mut_ptr().cast::<msx_core::mmusb::MmUsb>();
    // SAFETY: 위와 같다 — `MmUsb` 도 정수·배열·bool 뿐이라 0 바이트가 유효하다(약 1.1 MB).
    let vp = vmem.as_mut_ptr().cast::<msx_core::mmvid::MmVid>();
    // SAFETY: 위와 같다 — MmVid 도 정수·배열·bool 에 `Option` 필드가 들어 있다: `mmthumb::Thumb` 의 `t0`·`step_t0`(`Option<u32>`)·`mv`(`Option<MvFmt>`)·결과 캐시 칸(`Option<&'static mut [ThumbEnt]>`). 0 바이트가 `None` 이 되는 것은 Rust 가 보장하는 배치가 아니다 — `Option<u32>` 는 `Some(0)`, `Option<MvFmt>` 는 첫 종류(`Tile2`)·0 값의 `Some`, 캐시 칸 조각은 널 자리 최적화로 `None`(조각에는 문서화된 보장이 없음)이 될 수 있다. 어느 쪽이든 값 자체는 유효하고(참조를 널로 읽는 `Some` 은 없음), 이 필드들은 쓰기 전에 읽지 않는다: 시계 값은 요청 시작·틱 시작에 먼저 쓰고, `mv` 는 요청 시작에 먼저 비우고, 캐시 칸은 이 함수 뒤에서 자리를 잡으면 `enable_thumb_cache` 가 정하고, 못 잡으면 0 바이트 그대로 둔다(보통 `None` = 캐시 꺼짐; 그 전에는 틱이 돌지 않는다). 전원 투입 상태는 `enable_mmedia` 가 `reset` 으로 맞춘다(약 167 KB).
    #[allow(unsafe_code)]
    // 0 바이트가 유효한 바깥 크레이트 구조체 셋을 0 으로 채운 페이지 그대로 봄 (위 SAFETY — 스택을 지나지 않게)
    msx::enable_mmedia(
        m,
        Some(unsafe { &mut *p }),
        Some(unsafe { &mut *up }),
        Some(unsafe { &mut *vp }),
    );
    let mp4 = match make_mp4_engine(t) {
        Some(e) => {
            e.set_fast(ini.mp4_fast == Some(true)); // `Mp4Fast=1`: 빠른 화면 처리
            e.set_skip_nonref(ini.mp4_skip_nonref == Some(true)); // `Mp4SkipNonRef=1`: 비참조 프레임 해독 생략 (Main/High)
            msx::enable_mp4(m, Some(e));
            "MP4/MOV H.264 (Baseline/Main/High) + AAC-LC/ALAC/PCM"
        }
        None => "MP4 off: cannot allocate the decoder memory",
    };
    // 영상을 Gfx9000(V9990)으로 내보낼 때 쓰는 그림 작업 메모리 (Gfx9000 이 켜져 있어야 화면 13·14 가 열림)
    if let (Some(rgb), Some(prev), Some(diffused)) = (
        zeroed_slice::<u32>(t, msx_core::mmv9::RGB_N),
        zeroed_slice::<u32>(t, msx_core::mmv9::RGB_N),
        zeroed_slice::<u8>(t, msx_core::mmv9::RGB_N),
    ) {
        msx::enable_mmv9(
            m,
            Some(msx_core::mmv9::V9Mem {
                rgb,
                prev,
                diffused,
            }),
        );
    }
    // 카트리지 자체 화면(P4 = 15)의 그림 버퍼: 큰 화면(640×480, 1.2 MB)을 먼저 잡아 보고, 모자라면 작은 화면(384×240)만, 그래도 못 잡으면 없음 (EXTCAP caps2 bit0 = 0, P4 = 15 는 오류 6)
    if let Some(b) = zeroed_slice::<u32>(t, msx_core::mmcart::LARGE_N).or_else(|| zeroed_slice::<u32>(t, msx_core::mmcart::SMALL_N)) {
        msx::enable_mmcart(m, Some(b));
    }
    // TEXT(30h) 글꼴: 정적 자료(실행 파일 안, Galmuri9 ≈ 640 KB, C 와 같이 큰 글꼴 없음)
    msx::enable_text(m, Some(&shell::font::TEXT_SMALL), None); // C 와 같이 큰 글꼴 없음: 늘 Galmuri9
    // 영상 썸네일 결과 캐시 (최대 64 칸 ≈ 335 KB, 해독기·화면 작업 메모리를 다 잡은 **뒤에** — 모자라면 이것부터 포기): 메모리가 모자라면 절반씩 줄여 보고, 그래도 못 잡으면 캐시·앞서 만들기만 꺼짐 (MM 카트리지는 그대로 동작)
    for n in [msx_core::mmthumbcache::CACHE_MAX, msx_core::mmthumbcache::CACHE_MAX / 2, msx_core::mmthumbcache::CACHE_MAX / 4] {
        if let Some(c) = zeroed_slice_any::<msx_core::mmthumbcache::ThumbEnt>(t, n) {
            msx::enable_thumb_cache(m, Some(c)); // `ThumbEnt` 는 정수·배열뿐이라 0 바이트가 "빈 칸"으로 유효
            break;
        }
    }
    Some(mp4)
}

/// 네트워크 카트리지 꽂기에 필요한 값 (켜짐·롬·계획·드라이버)
struct BootNetIn {
    net_cart: bool,
    net_rom: Option<&'static mut [u8]>,
    net_plan: settings::NetPlan,
    net_drv: shell::cartctl::NetDrv,
    /// 슬롯 A 에 이미 카트리지를 골랐나
    has_cart: bool,
}

/// 롬·장치 꽂기 6 — 네트워크 카트리지(유선·무선)와 호스트 달기 (꽂는 순서·안내 줄 그대로)
fn boot_dev_net<'a>(
    t: &BspToken,
    m: &mut BootM<'a>,
    specials: &mut shell::cartctl::Specials<'a>,
    n: BootNetIn,
    net_proxy: &'a mut Option<io_boot::NetProxy>,
    cur: &Settings,
) {
    let BootNetIn {
        net_cart,
        net_rom,
        net_plan,
        net_drv,
        has_cart,
    } = n;
    // 네트워크 카트리지 "X86 네트워크"(유선 X86Ethernet 159 + 무선 x86wifi 168 을 합침, 포트 28h~2Bh): 슬롯 하나만 쓴다(2026-12-20 마스터님 결정, 슬롯은 기록한 칸 — 슬롯 A 에 이미 롬을 골랐으면 그 칸은 건너뜀).
    // 롬은 `Machines\Shared Roms\X86-Network.rom`(16 KiB, 있으면) 아니면 내장 UNAPI 롬(9.0.23 `assets\net\unapi.rom` 과 같음).
    // 통신은 같은 USB 컨트롤러의 USB 랜·PCI 랜(무선이 서면 무선랜, IO 코어)으로. 켜지는 카트리지는 그 드라이버가 동작하는 하나뿐이고(`cartctl::net_on_slot`), 나머지·드라이버가 없을 때는
    // 꺼져 슬롯에서 안 보인다. 무선이 켜진 카트리지면 롬이 부팅 때 안내 화면을 그리고 F2 를 3 초 기다린다(9.0.23 net_bootwait)
    if net_cart {
        let (rom, from_file): (&[u8], bool) = match net_rom.as_deref() {
            Some(r) => {
                let use_ = shell::cartctl::net_rom_of(r);
                (use_, core::ptr::eq(use_, r))
            }
            None => (shell::cartctl::NET_ROM, false),
        };
        if net_plan.dropped {
            say(
                t,
                format_args!(
                    "X86 Network cartridge: settings list more than one - only the first slot is used\n"
                ),
            );
        }
        // 합친 카트리지 하나만 꽂는다 (2026-12-20): 설정의 159·168 은 같은 카트리지의 별명이고, 읽은 값은 다시 쓸 때 그대로 둔다
        // 슬롯 A 에 이미 롬을 골랐으면 A 는 건너뛰고 다음 네트워크 슬롯에 꽂는다 (점검 2026-12-20)
        let pick = net_plan.insert_slot(has_cart);
        if let Some(slot) = pick.or(net_plan.slot) {
            let nm = "network cartridge X86 Network (ports 28h-2Bh)";
            let sl = (b'A' + slot as u8) as char;
            if pick.is_none() {
                say(
                    t,
                    format_args!("{nm}: slot A already has a cartridge - left out\n"),
                );
            } else if msx::insert_cart(m, slot, rom, Mapper::Net) {
                note(
                    t,
                    format_args!(
                        "{nm}: slot {sl} (ROM {})\n",
                        if from_file {
                            "Machines\\Shared Roms\\X86-Network.rom"
                        } else {
                            "built-in UNAPI ROM"
                        }
                    ),
                );
                specials.set(slot, Some(i32::from(net_plan.cand[slot]))); // 읽은 값(159·168)을 그대로 — 동작은 칩·스위치가 정함
            } else {
                say(
                    t,
                    format_args!("{nm}: this machine has no slot {sl} - left out\n"),
                );
            }
        }
        let kinds = specials.present_kinds(m);
        if kinds.iter().any(|&k| {
            i32::from(k) == shell::cartctl::NET_WIRED || i32::from(k) == shell::cartctl::NET_WIFI
        }) {
            shell::cartctl::net_resolve(m, &kinds, net_drv, net_plan.wired_on, net_plan.wifi_on);
            let mode = shell::cartctl::net_boot_mode(net_drv, net_plan.wired_on, net_plan.wifi_on);
            // 부팅 중 롬 기다리기의 안내 여부는 호스트가 스위치·칩으로 물음마다 정함 (시작 때 한 번 고정하지 않음)
            io_boot::NetProxy::set_switches(net_plan.wired_on, net_plan.wifi_on);
            if let Some(p) = net_proxy.as_mut() {
                io_boot::NetProxy::set_ssid_known(cur.net_ssid().is_some());
                m.dev.set_net_host(Some(p));
            } else {
                say(
                    t,
                    format_args!(
                        "network cartridge: no network driver running (needs a USB LAN, PCI LAN or Wi-Fi on the boot USB controller) - cartridge off\n"
                    ),
                );
            }
            if let Some(s) =
                shell::cartctl::net_on_slot(&kinds, net_drv, net_plan.wired_on, net_plan.wifi_on)
            {
                note(
                    t,
                    format_args!(
                        "network cartridge on: slot {} ({})\n",
                        (b'A' + s as u8) as char,
                        if mode == shell::cartctl::NetBootMode::WifiGuide {
                            "wifi guide"
                        } else {
                            "wired"
                        }
                    ),
                );
            }
        }
    } else if let Some(p) = net_proxy.as_mut() {
        // 네트워크 카트리지 없이 시작 (스위치만 켜져 있음): 실행 중에 꽂는 카트리지가 쓰도록 호스트를 미리 붙여 둔다 (호스트는 IO 코어 시작 때만 켤 수 있음)
        io_boot::NetProxy::set_switches(net_plan.wired_on, net_plan.wifi_on);
        io_boot::NetProxy::set_ssid_known(cur.net_ssid().is_some());
        m.dev.set_net_host(Some(p));
        note(
            t,
            format_args!(
                "network host ready without a cartridge (a network cartridge inserted later uses it)\n"
            ),
        );
    }
}

/// 롬·장치 꽂기 7 — Dual MSX PSG 와 Makoto(YM2608)
fn boot_dev_psg(
    t: &BspToken,
    m: &mut BootM<'_>,
    dual_psg: bool,
    makoto: bool,
    makoto_rom: &mut Option<&'static mut [u8]>,
) {
    // Dual MSX PSG: 두 번째 PSG(포트 10h~12h)
    if dual_psg {
        msx::enable_dual_psg(m, true);
        note(
            t,
            format_args!("Dual MSX PSG: second PSG on ports 10h-12h\n"),
        );
    }

    // Makoto (YM2608): 포트 14h~17h, ADPCM-B 샘플 램 256 KiB 를 따로 잡음. 리듬 롬(ADPCM-A 8 KiB)은 아직 없음 → 리듬만 무음.
    // FM Towns 도 켜져 있으면 9.0.23 `snd_sw_apply` 처럼 FM Towns 가 이김 — Makoto 칩은 켜지 않는다(같은 VGMPlay 자리를 둘이 쓰지 않게, 설정 값은 그대로)
    if makoto && m.dev.ext.fmd.is_some() {
        say(
            t,
            format_args!("Makoto (YM2608): off - FM Towns is on (FM Towns wins)\n"),
        );
    } else if makoto {
        match hal::uefi::alloc_pages(t, msx_core::msx::MAKOTO_RAM_SIZE, false) {
            Some(ram) => {
                let rom: &[u8] = makoto_rom.take().map_or(&[], |r| &*r);
                msx::enable_makoto(m, Some(ram), rom);
                note(
                    t,
                    format_args!(
                        "Makoto (YM2608): ports 14h-17h (rhythm ROM {})
",
                        if rom.is_empty() {
                            "not found: rhythm silent"
                        } else {
                            "loaded"
                        }
                    ),
                );
            }
            None => say(
                t,
                format_args!(
                    "Makoto (YM2608): cannot allocate memory
"
                ),
            ),
        }
    }
}

/// 일꾼 코어 묶음 — 화면 확대 줄 나눠 그리기(`par`)·MIDI 합성·영상 변환을 맡기는 갈래(`fork`)·칸별 큰 스택이 하나라도 있는가(`join_ok`)
struct BootPool<'a> {
    par: PoolPar<'a>,
    fork: PoolFork<'a>,
    join_ok: bool,
}

/// 일꾼 코어를 띄우고 큰 스택을 잡는다 (`main_loop` 앞쪽을 옮긴 것). `usb_reserved` = USB 입출력이 코어 하나를 예약했는가 (넘겨받은 USB 저장소가 있는가)
fn boot_pool(t: &BspToken, usb_reserved: bool) -> BootPool<'_> {
    // 일꾼 코어 (UI-3 V-7): 화면 확대 줄 나눠 그리기·MIDI 합성·음원 안 도우미. USB 입출력이 쓰는 예약 코어만 빼고 **남는 코어를 모두** 띄운다
    // (2026-12-13, 일꾼 다 쓰기 — 예전 상한 3 개를 없앰: 6 코어 Renoir 면 메인 + USB + 일꾼 4). MP Services 가 없거나 코어가 모자라면 일꾼 0 = 메인 혼자 (결과는 같음).
    let pool_info = rt_sched::uefi::start(
        t,
        &POOL,
        rt_sched::uefi::StartConfig {
            reserve: usize::from(usb_reserved),
            ..Default::default()
        },
    );
    note(
        t,
        format_args!(
            "workers: {} started (cores {}, reserved {}, wait {:?}) - screen scaling split {}\n",
            pool_info.workers,
            pool_info.cpus_enabled,
            pool_info.reserved_n,
            pool_info.wait,
            if pool_info.workers > 0 {
                "on"
            } else {
                "off (main core alone)"
            }
        ),
    );
    // 열 조사 (2026-12-17 LG 그램 95℃): 일꾼이 몇이고 무엇으로 기다리는지
    // 끄기가 다시 켜지는 LG 노트북에서 직접 끄기에 쓸 값 (다른 PC 는 None)
    CORES.store(
        pool_info.cpus_enabled as u32,
        core::sync::atomic::Ordering::Relaxed,
    );
    let par = PoolPar {
        t,
        on: pool_info.workers > 0,
    };
    // 일꾼 코어가 함께 하기 일(MIDI 합성·영상 화면 변환)을 돌릴 칸별 큰 스택. 못 잡은 칸은 일꾼에 안 맡긴다(펌웨어가 준 작은 AP 스택에서 돌리지 않으려고)
    let mut join_stack = [false; JOIN_SLOTS];
    if pool_info.workers > 0 {
        for (slot, ok) in join_stack.iter_mut().enumerate() {
            if JOIN_STACK[slot] == 0 {
                continue;
            }
            match hal::uefi::alloc_pages(t, JOIN_STACK[slot], false) {
                Some(st) => {
                    rt_sched::set_join_stack(slot, st);
                    *ok = true;
                }
                None => say(
                    t,
                    format_args!(
                        "join stack {slot}: out of memory - workers will not take {}\n",
                        match slot {
                            0 => "MIDI synthesis",
                            1 => "video conversion",
                            2 => "second MIDI synthesis lane",
                            3 => "synth helper (XP chips split per sample)",
                            4 => "ROM synth boot (XV-3080)",
                            _ => "synth helper (extra seat)",
                        }
                    ),
                ),
            }
        }
    }
    let fork = PoolFork {
        t,
        stack: join_stack,
    };
    let join_ok = join_stack.iter().any(|&b| b);
    BootPool { par, fork, join_ok }
}

/// 소리 열기 — HDA → USB audio → virtio-snd 차례로 열어 보고 장치 `Sound` 와 소리 묶음 `Audio` 를 돌려준다 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::new`)
fn boot_sound<'a>(
    t: &'a BspToken,
    tsc_hz: u64,
    audio_out: u8,
    usbio: &mut Option<io_boot::Storage>,
    mixer: Mixer,
    midi_out: shell::midicfg::MidiOut,
) -> (Sound<'a>, shell::audio::Audio) {
    // ---- 소리 (9.0.23: hda_init — 4 GiB 아래 DMA 영역, 없으면 소리 없이 돈다)
    // 소리 백엔드는 HDA → USB audio → virtio-snd 차례로 열어 보고, 앞이 안 되면 다음으로, 전부 안 되면 "지원 안 함" 줄을 알리고 소리 없이 돈다
    // (`shell::sndsel`). 어느 백엔드든 같은 `AudioOut` 이라 아래 프레임 고리는 그대로다.
    let mut sd = Sound {
        dev: None,
        present: shell::sndsel::Present::default(),
        usb_gen: 0,
        usb_req: None,
        usb_fail: None,
        usb_live: false,
        usb_name: shell::propwin::Txt::new(),
        status: "snd: no dma",
        info: hal::hda::Info::default(),
    };
    bootlog::diag_stage_risky("snd.init");
    usbmenu::bootlog_save(usbio.as_mut(), tsc_hz); // 넘겨받았으면 위험 단계 앞에서 기록 파일을 IO 코어로 (시험판 전용)
    if !bootlog::skip(bootlog::SKIP_SOUND) {
        use shell::sndsel::{Kind, Miss, Multi as SndOpen};
        let picked = shell::sndsel::pick(|kind| match kind {
            Kind::Hda => {
                // 4 GiB 아래 2 MiB 정렬 UC 영역 (9.0.23 main.c) → 부팅 전 DMA 보호(VT-d) PC 에서 HDA 에 허락받기 (vtd.c) → 출력 선택(`AudioOut`)대로 열기.
                // 어느 단계든 실패하면 다음 백엔드로(허락 없이) — 화면·키는 소리와 무관.
                let dma = hal::hda::alloc_dma(t).ok_or(Miss::Failed("no DMA area"))?;
                let dma_addr = dma.as_ptr() as usize;
                let vt = hal::uefi::vtd::hda_map(t, dma_addr, hal::hda::DMA_BYTES);
                note(t, format_args!("{}\n{}\n", vt.vt.as_str(), vt.map.as_str()));
                // 4(USB 소리 장치)는 HDA 에게는 "자동"
                let hda_pref = if audio_out == shell::sndsel::OUT_USB { 0 } else { audio_out };
                let r = hal::hda::Hda::init_ex(t, dma, hda_pref, vt.maps);
                let hda_pref = match &r {
                    Ok(h) => {
                        sd.status = "snd: on";
                        sd.info = h.info.clone();
                        h.pref()
                    }
                    Err((e, info)) => {
                        sd.status = *e;
                        sd.info = info.clone();
                        0
                    }
                };
                note(
                    t,
                    format_args!("{} [{}] out {}\n", sd.status, sd.info.as_str(), hda_pref),
                );
                bootlog::diag_note(format_args!("{} [{}]", sd.status, sd.info.as_str()));
                // 초기화 단계 줄 (코덱·GPIO·퀴크·코덱 0개 진단·멈춤 상태) — 시험판 전용
                match r {
                    Ok(h) => Ok(SndOpen::Hda(HdaDev { h, t })),
                    Err(("snd: no HDA", _)) => Err(Miss::Absent),
                    Err((e, _)) => Err(Miss::Failed(e.strip_prefix("snd: ").unwrap_or(e))),
                }
            }
            Kind::Usb => open_usb_audio(t, usbio.as_ref(), tsc_hz).map(SndOpen::Usb),
            Kind::Virtio => open_virtio_snd(t, tsc_hz).map(SndOpen::Virtio),
        });
        // 사용자 안내 줄 (유선·무선 안내와 같은 꼴). HDA 가 바로 열린 보통의 경우는 줄을 더하지 않는다.
        let mut line = [0u8; 200];
        let mut c = Cursor { b: &mut line, n: 0 };
        let _ = shell::sndsel::write_summary(&mut c, &picked);
        let n = c.n;
        let summary = core::str::from_utf8(&line[..n]).unwrap_or("sound: ?");
        if picked.kind() != Some(Kind::Hda) {
            say(t, format_args!("{summary}\n"));
        }
        bootlog::diag_note(format_args!("{summary}"));
        // 열린 것 하나 + (HDA·virtio 면) 뒤에 꽂힐 USB 소리 장치 자리를 같이 든다 — 실행 중 전환 (`snd_follow`)
        let spare = || usb_audio_spare(t, usbio.as_ref());
        match picked.dev {
            Some((Kind::Hda, SndOpen::Hda(h))) => {
                let (spk, hdmi) = h.h.outputs();
                (sd.present.speaker, sd.present.hdmi) = (spk, hdmi);
                bootlog::diag_note(format_args!("sound: outputs speaker={} hdmi={} usb-slot={}", u8::from(spk), u8::from(hdmi), u8::from(usbio.as_ref().is_some_and(|s| s.audio_port_any().is_some()))));
                sd.dev = SndDev::new(Some(h), spare(), None, Kind::Hda);
            }
            Some((Kind::Usb, SndOpen::Usb(u))) => {
                let (vid, pid, rate, exact) = u.port.info();
                sd.status = "snd: on (USB audio)";
                let mut b = [0u8; 96];
                let mut c = Cursor { b: &mut b, n: 0 };
                let _ = write!(
                    c,
                    "USB audio {vid:04X}:{pid:04X} {rate} Hz{}",
                    if exact { "" } else { " (converted)" }
                );
                let n = c.n;
                sd.info =
                    hal::hda::Info::from_text(core::str::from_utf8(&b[..n]).unwrap_or("USB audio"));
                sd.usb_live = true;
                sd.dev = SndDev::new(None, Some(u), None, Kind::Usb);
            }
            Some((Kind::Virtio, SndOpen::Virtio(v))) => {
                sd.status = "snd: on (virtio-snd)";
                sd.info = hal::hda::Info::from_text("virtio-snd 1AF4:1059 S16 48000 2ch");
                sd.present.virtio = true;
                sd.dev = SndDev::new(None, spare(), Some(v), Kind::Virtio);
            }
            Some(_) => {}
            // 소리 장치가 하나도 없어도 USB 자리가 있으면 든다 — 뒤에 꽂힌 USB 소리 장치로 소리를 낸다
            None => sd.dev = SndDev::new(None, spare(), None, Kind::Usb),
        }
    }
    let mut snd = Writer::new(sd.dev.as_ref().is_some_and(|d| {
        d.kind() == shell::sndsel::Kind::Hda && d.hda.as_ref().is_some_and(|h| h.h.pos_estimated)
    }));
    if sd
        .dev
        .as_ref()
        .is_some_and(|d| d.kind() != shell::sndsel::Kind::Hda)
    {
        snd.center_on_first_write(); // 이 둘은 열 때부터 돌고 있어 첫 쓰기 때 위치가 0 이 아니다 — 처음부터 목표 지연에 맞춘다
    }
    let audio = shell::audio::Audio::new(mixer, snd, midi_out); // 소리 묶음 (`App` 의 `audio` 필드가 됨)
    (sd, audio)
}

/// 부팅 입력 묶음 — `boot_input` 이 돌려준다 (`own_kbd`·`usb` 는 프레임 고리가 받고, `ps2`·`n_usb`·`mkbd`·`b2c` 는 시스템 보기 글에 쓰임)
struct BootInput {
    own_kbd: UsbKbd,
    usb: [UsbKbd; 8],
    hid: Ui,
    ps2: hal::uefi::ps2::Ps2Info,
    n_usb: usize,
    mkbd: u8,
    b2c: Option<u8>,
}

/// 입력 장치 열기 — PS/2·USB 키보드·마우스·게임패드와 기종 키보드 배열을 잡아 `BootInput` 으로 돌려준다 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::new`)
#[allow(clippy::too_many_arguments)]
fn boot_input<'a>(
    t: &BspToken,
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    usbio: Option<&io_boot::Storage>,
    ini: &Settings,
    spec: &Spec<'_>,
    key_layout: u8,
    remap: [u8; 256],
    mouse_port_cfg: i8,
    early_connect: bool,
    pre_ps2: Option<hal::uefi::ps2::Ps2Info>,
) -> BootInput {
    // ---- 키보드 (9.0.23: 펌웨어 PS/2·USB 키보드 드라이버를 떼고 직접 받음)
    if !early_connect {
        hal::uefi::connect_all(t);
    }
    // (USB 넘겨받기는 위 카트리지 고르기 앞에서 이미 했다 — 이 컨트롤러의 키보드는 입력 링으로 받는다)
    bootlog::diag_stage("kbd.own");
    let own_kbd = UsbKbd::default();
    bootlog::diag_stage("kbd.mouse");
    // USB 마우스가 있으면 MSX 마우스를 포트 1 에 꽂는다. 마우스 프로그램이 8번 핀을 건드릴 때만 마우스로 보이고
    // 그렇지 않으면 조이스틱으로 읽히므로(9.0.23 4.0.2) 조이스틱 게임에는 영향이 없다.
    if usbio.is_some_and(|s| s.has_mouse()) {
        m.dev.io.mouse_port = mouse_port_cfg;
    }
    bootlog::diag_stage("kbd.ps2"); // 아래 단계마다 걸린 시간 (2026-12-18 1번 노트북 7.4 초 조사)
    let ps2 = pre_ps2.unwrap_or_else(|| hal::uefi::ps2::start(t)); // 펌웨어 길 메뉴가 이미 시작했으면 그 결과
    usbmenu::pc_keys_init(t, ps2.present); // 넘겨받은 USB 의 창도 노트북 자판을 듣게
    bootlog::diag_stage("kbd.usb");
    let n_usb = hal::uefi::usbkbd::scan(t);
    // 입력 장치: 마우스(USB·PS/2·터치패드)·게임패드·키보드 조이스틱 (9.0.23 `mouse_frame`·`update_joystick`)
    let mut inp = inputdev::InputDevs::new(&ini.input, mouse_port_cfg, ini.mouse_port.is_some());
    inp.set_own_pads(usbio.map_or(0, |s| s.pad_mask()));
    inp.set_own_mouse(usbio.is_some_and(|s| s.mouse_now()));
    inp.init_ps2(ps2.mouse);
    bootlog::diag_stage("kbd.i2c");
    drvboot::touch_try(true); // 터치패드 블록 후보가 있으면 "시도 중" 표시 (멈추면 다음 부팅이 그 파일을 건너뜀)
    inp.init_i2c(t);
    drvboot::touch_try(false);
    bootlog::diag_stage("kbd.hid");
    inp.scan(t);
    // 기종 키보드 (9.0.23 kbd_apply): BIOS 가 DI; JP 로 시작하면 0x002C 바이트 + config.ini KeyLayout(C-BIOS = european).
    // 리셋 직후 칸 0 = 슬롯 0(-0) 주 BIOS
    let b2c = (m.mem_read(0) == 0xF3 && m.mem_read(1) == 0xC3).then(|| m.mem_read(0x2C));
    let mkbd = keymap::detect(Some(spec.prof.key_layout), b2c);
    let mut kb = Keyboard::new(key_layout, mkbd);
    kb.shortcuts = ini.shortcuts.unwrap_or_default(); // 단축키 표 (INI `Shortcuts2`, 없으면 9.0.23 기본)
    if remap.iter().any(|&c| c != 0) {
        kb.set_remap(&remap);
    }
    let usb = [
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
        UsbKbd::default(),
    ];
    let hid = Ui {
        kb,
        inp,
        remap,
        kbd16: [0xFFu8; 16],
    }; // 입력 묶음 (키보드·입력 장치·사용자 키 배치·키 행렬 16 바이트)
    BootInput {
        own_kbd,
        usb,
        hid,
        ps2,
        n_usb,
        mkbd,
        b2c,
    }
}

/// SRAM 불러오기 결과 — `boot_sram` 이 돌려준다 (SRAM 저장 제어·슬롯별 롬 경로·슬롯별 특수 카트리지 여부)
struct BootSram {
    sram_ctl: Option<cartio::SramCtl>,
    sram_rom: [([u8; io_svc::PATH_MAX], usize); msx::CART_SLOTS],
    sram_special: [bool; msx::CART_SLOTS],
}

/// 카트리지 SRAM·플래시·기종 펌웨어 SRAM 불러오기 — USB 의 `SRAM` 폴더에서 읽고 슬롯별 롬 경로·특수 여부를 돌려준다 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::new`)
fn boot_sram(
    t: &BspToken,
    tsc_hz: u64,
    m: &mut msx_core::machine::Machine<'_, msx::Msx<'_, ()>>,
    cart_path: Option<&str>,
    name: &str,
    usbio: &mut Option<io_boot::Storage>,
    fwv: &mut Option<&'static mut fwvol::FwVols>,
) -> BootSram {
    let cart_none = cart_path.is_none();
    // ---- 카트리지 SRAM·플래시·기종 펌웨어 SRAM (9.0.23 sram_load·fw_sram_load): USB 의 SRAM\ 폴더에서 불러오고,
    // 바뀐 뒤 2 초와 끝낼 때 되돌려 쓴다(쓰기는 DiskWrite 일 때만 — 이 판의 USB 쓰기 옵트인 규칙)
    let mut sram_ctl = cartio::SramCtl::new(t);
    // 슬롯마다 롬 파일 경로 (9.0.23 cart_path[n]) — 복사해 둔다(F9 메뉴가 `pick_name` 을 고칠 수 있으므로 빌려 두면 안 됨)
    let mut sram_rom = [([0u8; io_svc::PATH_MAX], 0usize); msx::CART_SLOTS];
    if let Some(c) = cart_path {
        let n = c.len().min(io_svc::PATH_MAX);
        sram_rom[0].0[..n].copy_from_slice(&c.as_bytes()[..n]);
        sram_rom[0].1 = n;
    }
    // 슬롯마다 특수 카트리지인지 (9.0.23 cart_special[n]): 시작 때 롬 파일은 슬롯 A 에만 고르므로, 그 밖의 꽂힌 칸은 특수 카트리지
    let sram_special: [bool; msx::CART_SLOTS] =
        core::array::from_fn(|n| m.dev.slots.carts[n].is_some() && (n != 0 || cart_none));
    if let Some(sc) = sram_ctl.as_mut() {
        let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
        };
        if let Some(v) = vol {
            let k = sc.load(m, &sram_src(&sram_rom, &sram_special, name), v, tsc_hz);
            if k > 0 {
                note(
                    t,
                    format_args!("SRAM: {k} saved file(s) loaded from SRAM\\\n"),
                );
            }
        }
    }
    BootSram {
        sram_ctl,
        sram_rom,
        sram_special,
    }
}

/// MIDI 기계 틀과 소프트웨어 음원 켜기 — 특수 카트리지를 모두 꽂은 뒤 MIDI 단자를 보고 기계 목록·소프트웨어 음원(SoundFont·MT-32·SC-55)을 정한다. 쓰지 않은 기계 틀 메모리를 돌려준다 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::new`)
#[allow(clippy::too_many_arguments)]
fn boot_midi<'a>(
    t: &BspToken,
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    midi_cfg: &shell::midicfg::MidiCfg,
    midi_synth: u8,
    midi_assets: &mut shell::midiload::MidiLoad,
    sf_name: &str,
    midi_out: &mut shell::midicfg::MidiOut,
    sc55_set: u8,
    pruned: &mut Option<(shell::midiguard::Block, u8)>,
    keep: &mut MidiCarry,
) -> Option<(
    &'static mut msx_core::mididev::MidiBus,
    &'static mut msx_core::mididev::MidiRec,
)> {
    // ---- MIDI 기계 틀 (위 `midi_out` 선언 자리의 설명). 9.0.23 부팅 차례처럼 특수 카트리지(MSX-MIDI·SFG·Music Module)를 모두 꽂은 **뒤에** MIDI 단자를 본다.
    // 기계 틀 메모리는 단자가 없어도 잡아 두고(약 60 KiB), 단자가 생겼을 때만 기계에 끼운다
    let placed = hal::uefi::alloc_pages(
        t,
        core::mem::size_of::<msx_core::mididev::MidiBus>()
            + core::mem::size_of::<msx_core::mididev::MidiRec>()
            + 8192,
        false,
    )
    .and_then(|mem| {
        // 방금 따로 잡은 페이지(정렬 4 KiB, 크기 충분)를 둘로 갈라 한 번씩만 놓고 이 프로그램이 끝날 때까지 안 돌려준다 — Gm5 와 같은 방식
        let (a, b) = mem.split_at_mut(
            core::mem::size_of::<msx_core::mididev::MidiBus>().next_multiple_of(4096),
        );
        Some((
            hal::place::place(a, msx_core::mididev::MidiBus::new()).ok()?,
            hal::place::place(b, msx_core::mididev::MidiRec::new()).ok()?,
        ))
    });
    let mut placed: Option<(
        &'static mut msx_core::mididev::MidiBus,
        &'static mut msx_core::mididev::MidiRec,
    )> = placed;
    if let Some((bus, _)) = placed.as_mut() {
        midi_cfg.build(midi_synth, bus);
        // 이 PC 의 코어로 못 돌릴 음원은 꽂지 않는다 (설정 줄은 그대로 — 코어가 넉넉한 PC 에서는 다시 꽂힘, 2026-12-12)
        let w = shell::midiguard::workers_of(m.dev.ext.fork.0);
        *pruned = shell::midiguard::prune(bus, w, sc55_set);
        if let Some((b, kind)) = *pruned {
            note(t, format_args!("MIDI: {} not plugged ({:?}, workers {w})\n", msx_core::mididev::class(kind).name, b));
        }
    }
    // 꺼 둔 MIDI OUT 단자 (설정 `MidiJackOff`) — 기계 틀이 붙을 때 `midi_apply` 가 틀에도 넣는다
    m.dev.ext.synth.jack_off = midi_cfg.jack_off.unwrap_or(0) & 7;
    // MSX 보호: 무거운 MIDI 음원 계산을 일꾼에 기다리지 않고 맡겨 두는 자리 (줄 약 650 KiB — 판 둘의 입력 줄·소리 줄. 일꾼은 입력이 있는 동안 계속 만든다). 일꾼이 없으면 쓰이지 않고 예전 길 그대로다
    if let Some(mem) = hal::uefi::alloc_pages(t, core::mem::size_of::<msx::MidiLink>() + 8192, false)
        && let Some(mem2) = hal::uefi::alloc_pages(t, core::mem::size_of::<msx::MidiPipe>() + 8192, false)
        && let Ok(link) = hal::place::place(mem, msx::MidiLink::new())
        && let Ok(p) = hal::place::place(mem2, msx::MidiPipe::new(link))
    {
        msx::enable_midipipe(m, Some(p));
    }
    if m.dev.io.midi.on || m.dev.sfg_midi().is_some() || m.dev.mm_midi().is_some() {
        match placed.take() {
            Some((bus, rec)) => {
                for (i, d) in bus.devs().iter().enumerate() {
                    note(
                        t,
                        format_args!(
                            "MIDI: device {} = {} (opt {}, channels {:04X}, vol {}, port {})\n",
                            i + 1,
                            msx_core::mididev::class(d.kind).name,
                            d.opt,
                            d.rx_mask,
                            d.vol,
                            d.port
                        ),
                    );
                }
                msx::enable_midibus(m, Some(bus));
                midi_out.rec = Some(rec);
            }
            None => say(
                t,
                format_args!("MIDI: cannot allocate the device list - one software synth\n"),
            ),
        }
    }
    let synth_on = match m.dev.ext.synth.midibus.as_deref() {
        Some(b) => shell::midicfg::wants_synth(b),
        None => midi_synth != 0,
    };
    // 소프트웨어 MIDI 음원(9.0.23 gmsynth·mt32·Nuked-SC55): MIDI 단자(MSX-MIDI·SFG·Music Module)가 있고 꽂힌 소프트웨어 기계가 있으면 켠다 (GT 도 같음 — 내장 MIDI 음원 없음).
    // 방식(MidiSynth)은 FM(늘 바탕으로 깔림) · SoundFont · MT-32/CM-32L 롬 · SC-55 롬 · 끔. 롬이 없거나 맞지 않으면 SoundFont → FM (9.0.23 gm_set_mode).
    if (m.dev.io.midi.on || m.dev.sfg_midi().is_some() || m.dev.mm_midi().is_some()) && !synth_on {
        note(
            t,
            format_args!(
                "MIDI: software synth off (MidiSynth=0)
"
            ),
        );
    } else if m.dev.io.midi.on || m.dev.sfg_midi().is_some() || m.dev.mm_midi().is_some() {
        // 방금 따로 잡은 페이지(정렬 4 KiB, 크기 충분)에 한 번만 놓고 이 프로그램이 끝날 때까지 안 돌려준다 — Y8950 칩 메모리와 같은 방식
        // 지난 기종에서 넘겨받은 GM 음원이 있으면 그것을 (읽어 넣은 SoundFont 도 그대로)
        let kept = keep.gm.take().map(|(g, _, _)| g);
        match kept.or_else(|| {
            hal::uefi::alloc_pages(t, core::mem::size_of::<msx_core::gmsynth::Gm5>() + 4096, false)
                .and_then(|mem| hal::place::place(mem, msx_core::gmsynth::Gm5::new()).ok())
        }) {
            Some(gm) => {
                let gm: &'static mut msx_core::gmsynth::Gm5 = gm;
                let mut sf_note = None;
                if let Some(sf) = midi_assets.sf.take() {
                    let r = gm.load_sf2(0, sf);
                    sf_note = Some((r, gm.sf2_presets(0), sf.len()));
                }
                if let Some(sf) = midi_assets.gs_sf.take() {
                    let _ = gm.load_sf2(1, sf); // GS 기계의 SoundFont (9.0.23 `GsSoundFont`)
                }
                msx::enable_soft_midi(m, Some(gm));
                if let Some((r, presets, len)) = sf_note {
                    if r == 0 {
                        note(
                            t,
                            format_args!(
                                "MIDI: SoundFont {} loaded ({presets} presets, {} KiB)
",
                                sf_name,
                                len >> 10
                            ),
                        );
                    } else {
                        say(
                            t,
                            format_args!(
                                "MIDI: SoundFont {} is not a valid .sf2 file
",
                                sf_name
                            ),
                        );
                    }
                }
                if let Some(s) = midi_assets.mt32.take() {
                    msx::enable_mt32(m, Some(s));
                    note(
                        t,
                        format_args!(
                            "MIDI: {} ready - ROM {}
",
                            midi_assets.mt32_label,
                            m.dev
                                .ext
                                .synth
                                .mt32
                                .as_deref()
                                .map_or("", |s| s.control_rom_name())
                        ),
                    );
                }
                if let (Some(c), Some(w)) = (midi_assets.cm32p.take(), midi_assets.cm_waves.take()) {
                    msx::enable_cm32p(m, Some((c, w)));
                    note(t, format_args!("MIDI: CM-32P attached to the MT-32 (CM-64, channels 11-16)\n"));
                }
                if let Some(s) = midi_assets.sc88pro.take() {
                    msx::enable_sc55_booted(m, Some(s)); // SC-88Pro 도 같은 자리
                    note(t, format_args!("MIDI: SC-88Pro ready\n"));
                }
                if let Some(s) = midi_assets.sc8820.take() {
                    msx::enable_sc55_booted(m, Some(s)); // SC-8820 도 같은 자리
                    note(t, format_args!("MIDI: SC-8820 ready\n"));
                }
                if let Some(s) = midi_assets.sc8850.take() {
                    msx::enable_sc55_booted(m, Some(s)); // SC-8850 도 같은 자리
                    note(t, format_args!("MIDI: SC-8850 ready\n"));
                }
                if let Some(s) = midi_assets.jv1080.take() {
                    msx::enable_sc55_booted(m, Some(s)); // JV-1080 도 같은 자리
                    note(t, format_args!("MIDI: JV-1080 ready\n"));
                }
                if let Some(s) = midi_assets.xv3080.take() {
                    msx::enable_sc55_booted(m, Some(s)); // XV-3080 도 같은 자리
                    note(t, format_args!("MIDI: XV-3080 ready\n"));
                }
                if let Some(s) = midi_assets.mv30.take() {
                    msx::enable_sc55_booted(m, Some(s)); // MV-30 도 같은 자리
                    note(t, format_args!("MIDI: MV-30 ready\n"));
                }
                if let Some(s) = midi_assets.sc88.take() {
                    msx::enable_sc55_booted(m, Some(s)); // SC-88 도 SC-55 와 같은 자리 (부팅은 `midiload` 가 이미 돌렸음)
                    note(t, format_args!("MIDI: SC-88 ready\n"));
                }
                if let Some(s) = midi_assets.sc55.take() {
                    msx::enable_sc55_booted(m, Some(s)); // 롬 부팅·GS 리셋은 읽기 진행자(`midiload`)가 이미 돌렸음
                    note(t, format_args!("MIDI: {} ready\n", midi_assets.sc55_label));
                }
                // 지난 기종에서 넘겨받은 롬 음원 (고르기가 같아 롬을 다시 읽지 않았음 — 음원 상태 그대로)
                if let Some((s, _, cm)) = keep.mt32.take() {
                    msx::enable_mt32(m, Some(s));
                    if let Some(c) = cm {
                        msx::enable_cm32p(m, Some(c));
                    }
                    note(t, format_args!("MIDI: MT-32 kept from the last machine\n"));
                }
                if let Some((s, set)) = keep.sc55.take() {
                    msx::enable_sc55_booted(m, Some(s));
                    note(t, format_args!("MIDI: GS synth (set {set}) kept from the last machine\n"));
                }
                use msx_core::gmsynth::GmMode;
                let want = match midi_synth {
                    1 => GmMode::Fm,
                    2 => GmMode::Sf2,
                    3 => GmMode::Mt32,
                    _ => GmMode::Sc55,
                };
                msx::set_midi_synth(m, want);
                let used =
                    match m.dev.midi_engine() {
                        msx::MidiEngine::Mt32 => "MT-32/CM-32L ROM",
                        msx::MidiEngine::Sc55 => "SC-55 ROM",
                        _ if m.dev.ext.synth.gm.as_deref().is_some_and(|g| {
                            g.mode(msx_core::gmsynth::GM_INST_SOLO) == GmMode::Sf2
                        }) =>
                        {
                            "SoundFont"
                        }
                        _ => "FM",
                    };
                if midi_synth == 1 {
                    note(t, format_args!("MIDI: software GM synth (FM) ready - used when no USB MIDI device is connected
"));
                } else {
                    let fell = (want == GmMode::Mt32 && used != "MT-32/CM-32L ROM")
                        || (want == GmMode::Sc55 && used != "SC-55 ROM")
                        || (want == GmMode::Sf2 && used != "SoundFont");
                    note(t, format_args!("MIDI: software synth = {used}{} - used when no USB MIDI device is connected
", if fell { " (selected ROM/SoundFont not available: fallback)" } else { "" }));
                }
            }
            None => say(
                t,
                format_args!(
                    "MIDI: cannot allocate the software synth memory
"
                ),
            ),
        }
    }
    placed
}

/// 특수 카트리지 표의 일반 종류 꽂기 — 설정 `Cart1Special=`·`Cart2Special=` 의 RAM·MegaRAM·FM-PAC·SCC·플래시·IDE 등을 슬롯에 꽂는다 (`main_loop` 앞쪽을 옮긴 것, 구조조정 P4 5-A `App::new`)
fn boot_special_carts<'a>(
    t: &BspToken,
    tsc_hz: u64,
    m: &mut msx_core::machine::Machine<'a, msx::Msx<'a, ()>>,
    specials: &mut shell::cartctl::Specials<'a>,
    (ini, machine_id): (&Settings, &str), // 설정과 기종 이름 (X86 Multimedia 복원의 내장 롬 가림용)
    usbio: &mut Option<io_boot::Storage>,
    fwv: &mut Option<&'static mut fwvol::FwVols>,
) {
    // ---- 특수 카트리지 표(`msx_core::spcat`)의 일반 종류 (`Cart1Special=`·`Cart2Special=`): RAM·MegaRAM·FM-PAC·PAC·SCC·SCC-I·Ese-RAM·Ese-SCC·MFR·플래시·MSX-DOS2·IDE·FS-CA1 …
    // 위에서 따로 다룬 장치나 롬 파일이 이미 슬롯을 채웠으면 건너뜀. 롬이 필요한 종류는 `Machines\` 아래 후보를 차례로 읽는다.
    {
        let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
        };
        if let Some(v) = vol
            && let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false)
        {
            for n in 0..msx::CART_SLOTS {
                let Some(sp) = ini.cart_special[n].and_then(|x| {
                    msx_core::spcat::by_kind(msx_core::spcat::kind_from_setting(i32::from(x)))
                }) else {
                    continue;
                };
                if matches!(sp.how, msx_core::spcat::SPK_VHD | msx_core::spcat::SPK_VHD3) {
                    continue; // X86MSX 가상 하드는 위의 시작 길(`vhd_cart`)이 슬롯 A 에 꽂음 — 롬을 만들어야 하므로 이 일반 길은 안 씀
                }
                if m.dev.slots.carts[n].is_some() || !shell::cartctl::slot_available(m, n) {
                    continue;
                }
                let mut rom_buf = None;
                let mut rom_n = 0usize;
                if shell::cartctl::reads_rom(sp) {
                    rom_buf = hal::uefi::alloc_pages(t, msx::ROM_MAX, false);
                    if let Some(b) = rom_buf.as_deref_mut() {
                        for cand in shell::cartctl::rom_candidates(sp) {
                            let mut pb = PathBuf::new();
                            pb.push("\\Machines\\").push(cand);
                            if let Some(k) = usbmenu::read_path(v, tsc_hz, scr, pb.as_str(), b) {
                                rom_n = k;
                                break;
                            }
                        }
                    }
                }
                // X86 Multimedia 가 슬롯 A 가 아닌 곳에 꽂혀 있던 기록(기종 상태 저장 2 는 슬롯마다 기억): 실행 중 꽂기(`main_loop` 의 `SPK_MMEDIA`)와 같이
                // 소리·USB·영상 장치를 처음 한 번 달고, 롬은 `Machines\Shared Roms\X86-Multimedia.rom`(있으면) 또는 내장본으로 준다 (`needs_rom` 이 false 라 위에서는 안 읽음)
                let mm = sp.how == msx_core::spcat::SPK_MMEDIA;
                let mm_img;
                if mm {
                    let mut mm_file = hal::uefi::alloc_pages(t, SLOT_A_SPECIAL_ROM, false);
                    let mm_n = mm_file.as_deref_mut().and_then(|b| {
                        usbmenu::read_path(
                            &mut *v,
                            tsc_hz,
                            &mut *scr,
                            "\\Machines\\Shared Roms\\X86-Multimedia.rom",
                            b,
                        )
                    });
                    mm_img = mm_rom_image(
                        mm_file.as_deref().filter(|_| mm_n.is_some()),
                        machine_id,
                    );
                    if m.dev.ext.mm.mvs.is_none() {
                        let _ = mm_attach(t, m, ini);
                    }
                } else {
                    mm_img = [0xFF; SLOT_A_SPECIAL_ROM];
                }
                let rom = if mm {
                    Some(&mm_img[..])
                } else {
                    rom_buf
                        .as_deref()
                        .filter(|_| rom_n > 0)
                        .map(|b| &b[..rom_n])
                };
                // 외부장치(MSX-AUDIO·FS-CA1·MoonSound·Joyrex·Makoto·MSX-MIDI·SFG·디스크 인터페이스 …)도 같은 길 — 칩 메모리는 `extdev` 가 잡음
                match extdev::insert(t, m, specials, n, sp, rom, Some(&mut *v), tsc_hz) {
                    Ok(ins) => {
                        note(
                            t,
                            format_args!(
                                "special cartridge: slot {} = {} ({}), rom file {} bytes\n",
                                (b'A' + n as u8) as char,
                                sp.name,
                                ins.mapper.name(),
                                rom.map_or(0, <[u8]>::len)
                            ),
                        );
                    }
                    Err(e) => say(
                        t,
                        format_args!("special cartridge {}: {e:?} - left out\n", sp.name),
                    ),
                }
            }
        }
    }
}
/// 디스크·하드 잇기 1 — 기종별 기록의 하드 이미지(마스터)·슬레이브를 USB 에서 찾아 `extra.hard`·`path_h2` 에 적는다 (슬레이브는 돌려줌, 안내 줄 그대로)
fn boot_hd_record(
    t: &BspToken,
    tsc_hz: u64,
    usbio: &mut Option<io_boot::Storage>,
    fwv: &mut Option<&'static mut fwvol::FwVols>,
    hd: [&str; 2],
    extra: &mut usbmenu::Extra,
    path_h2: &mut [u8; io_svc::PATH_MAX],
) -> Option<(usize, u64)> {
    let mut slave_boot: Option<(usize, u64)> = None; // (경로 길이, 크기) — 경로는 `path_h2`
    // 기종별 기록의 하드 이미지 (9.0.23 `env_apply` 의 `hd_insert`·`hd2_insert`): 메뉴에서 따로 고르지 않았을 때, 기록한 파일이 지금 USB 에 있으면 그것을.
    // 슬레이브(`hd2`)는 9.0.23 처럼 마스터를 기록에서 꽂았을 때만 (마스터가 붙은 뒤 아래에서 잇는다)
    if extra.hard.is_none()
        && extra.hard_mem.is_none()
        && !hd[0].is_empty()
        && hd[0].len() <= extra.path_h.len()
    {
        let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
            Some(s) => Some(s as &mut dyn usbmenu::Vol),
            None => fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
        };
        let p = hd[0];
        if let Some(v) = vol
            && let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false)
        {
            match usbmenu::size_path(v, tsc_hz, scr, p).filter(|&sz| sz >= 512) {
                Some(sz) => {
                    extra.path_h[..p.len()].copy_from_slice(p.as_bytes());
                    extra.hard = Some((p.len(), sz));
                    note(t, format_args!("machine record: hard disk image {p}\n"));
                }
                None => say(
                    t,
                    format_args!("machine record: hard disk image {p} not found - left out\n"),
                ),
            }
            let p2 = hd[1];
            if extra.hard.is_some() && !p2.is_empty() && p2.len() <= path_h2.len() {
                match usbmenu::size_path(v, tsc_hz, scr, p2).filter(|&sz| sz >= 512) {
                    Some(sz) => {
                        path_h2[..p2.len()].copy_from_slice(p2.as_bytes());
                        slave_boot = Some((p2.len(), sz));
                        note(
                            t,
                            format_args!("machine record: slave hard disk image {p2}\n"),
                        );
                    }
                    None => say(
                        t,
                        format_args!(
                            "machine record: slave hard disk image {p2} not found - left out\n"
                        ),
                    ),
                }
            }
        }
    }
    slave_boot
}

/// `boot_hd_image` 가 돌려주는 값: (SCSI 하드 (경로 길이, 섹터 수), 가상 하드 카트리지로 미룬 이미지 (경로 길이, 크기))
type HdImage = (Option<(usize, u32)>, Option<(usize, u64)>);
/// 디스크·하드 잇기 2 — 메뉴에서 고른 하드 이미지(IDE·SCSI·묶음 안 이미지)를 달고, 가상 하드 카트리지로 미룰 것은 돌려준다: (SCSI 하드 (경로 길이, 섹터 수), 미룬 이미지 (경로 길이, 크기))
#[allow(clippy::too_many_arguments)]
fn boot_hd_image(
    t: &BspToken,
    tsc_hz: u64,
    m: &mut BootM<'_>,
    usbio: &mut Option<io_boot::Storage>,
    link: &mut IoLink,
    extra: &mut usbmenu::Extra,
    ini: &Settings,
    scsi_dirty: Option<&'static shell::scsihd::Dirty>,
    hd_block: bool,
    disk_write: bool,
    vhd_cart_ok: bool,
) -> HdImage {
    // SCSI 카트리지(Gouda·MEGA-SCSI·WAVE-SCSI)가 꽂혀 있으면 같은 이미지를 SCSI 하드디스크(ID 0)로: 통째로 메모리에 올려 동기 저장소로 낸다
    // (SPC·WD33C93 은 비동기 읽기를 못 기다림). 쓰기는 메모리에만 하고 끝낼 때 바뀐 64 KiB 조각을 USB 파일에 제자리로 되돌려 쓴다.
    let scsi_cart = m.dev.slots.carts.iter().flatten().any(|c| {
        matches!(
            c.mapper,
            Mapper::Gouda | Mapper::MegaScsi | Mapper::WaveScsi
        )
    });
    let mut vhd_img_pending: Option<(usize, u64)> = None; // IDE 가 없고 가상 하드 카트리지가 있을 때 잇기를 미룬 하드 이미지: (경로 길이, 크기)
    let mut scsi_hd: Option<(usize, u32)> = None; // (경로 길이 = `extra.path_h` 앞, 섹터 수)
    if let Some((pl, size)) = extra.hard.take() {
        let path = core::str::from_utf8(&extra.path_h[..pl]).unwrap_or("?");
        let hdk = if scsi_cart {
            "SCSI hard disk"
        } else {
            "IDE hard disk"
        };
        if scsi_cart || (usbio.is_none() && m.dev.has_ide()) {
            let mib = size >> 20;
            if size as usize > shell::scsihd::MAX_BYTES {
                say(
                    t,
                    format_args!(
                        "{hdk}: {path} is {mib} MiB, more than the {} MiB limit - disk left absent\n",
                        shell::scsihd::MAX_BYTES >> 20
                    ),
                );
            } else if let Some(st) = (match usbio.as_mut() {
                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                None => link.fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol),
            }) && let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false)
                && let Some(img) = hal::uefi::alloc_pages(t, size as usize, false)
                && let Some(ip) = hal::uefi::alloc_pages(
                    t,
                    core::mem::size_of::<shell::scsihd::ScsiDisk<'static>>() + 64,
                    false,
                )
            {
                note(
                    t,
                    format_args!(
                        "{hdk}: loading {path} ({size} bytes, {mib} MiB) into memory...\n"
                    ),
                );
                let mut next = 16usize << 20;
                let ok = usbmenu::read_file_progress(
                    st,
                    tsc_hz,
                    path,
                    size as usize,
                    scr,
                    img,
                    &mut |off| {
                        if off >= next {
                            note(t, format_args!("{hdk}: {} / {mib} MiB\n", off >> 20));
                            next = off + (16 << 20);
                        }
                    },
                );
                if ok {
                    let sectors = (size / 512).min(u64::from(u32::MAX)) as u32;
                    let img: &'static mut [u8] = img;
                    // 방금 따로 잡은 페이지(정렬 4 KiB, 크기 충분)에 한 번만 놓고 이 프로그램이 끝날 때까지 안 돌려준다 — Y8950 칩 메모리와 같은 방식
                    if let Some(dirty) = scsi_dirty
                        && let Ok(io) = hal::place::place(
                            ip,
                            shell::scsihd::ScsiDisk::new(img, sectors, disk_write, dirty),
                        )
                    {
                        m.dev.media.ide.dev[0].attach(sectors);
                        m.dev.media.ide.async_mode = false;
                        m.dev.media.ide_io[0] = Some(io);
                        scsi_hd = Some((pl, sectors));
                        note(
                            t,
                            format_args!(
                                "{hdk}: {path} ({sectors} sectors, {mib} MiB in memory, {})\n",
                                if disk_write {
                                    "writable - changed 64 KiB chunks are written back to the USB at exit"
                                } else {
                                    WP_HINT
                                }
                            ),
                        );
                    }
                } else {
                    say(
                        t,
                        format_args!("{hdk}: reading {path} failed - disk left absent\n"),
                    );
                }
            } else {
                say(
                    t,
                    format_args!(
                        "{hdk}: {path} ({mib} MiB) cannot be loaded (no memory or no volume) - disk left absent\n"
                    ),
                );
            }
        } else if m.dev.has_ide()
            && let Some(buf) = hal::uefi::alloc_pages(t, 128, false)
        {
            let buf: &'static [u8] = {
                buf[..pl].copy_from_slice(&extra.path_h[..pl]);
                buf
            };
            let sectors = (size / 512).min(u64::from(u32::MAX)) as u32;
            m.dev.media.ide.dev[0].attach(sectors);
            m.dev.media.ide.async_mode = true;
            let mut opened = false;
            if hd_block && let Some(st) = usbio.as_mut() {
                match st.open_block_image(path, size, disk_write) {
                    Ok(client) => match (
                        hal::uefi::alloc_pages(
                            t,
                            core::mem::size_of::<usbmenu::BlkCell>() + 64,
                            false,
                        ),
                        hal::uefi::alloc_pages(
                            t,
                            core::mem::size_of::<usbmenu::BlockHdIo>() + 64,
                            false,
                        ),
                    ) {
                        (Some(cp), Some(ip)) => {
                            // 방금 따로 잡은 페이지 둘(정렬 4 KiB, 크기 충분)에 한 번씩만 놓고 이 프로그램이 끝날 때까지 안 돌려준다 — Y8950 칩 메모리와 같은 방식
                            let cell: Option<&'static usbmenu::BlkCell> =
                                hal::place::place(cp, core::cell::RefCell::new(client))
                                    .ok()
                                    .map(|c| &*c);
                            match cell.and_then(|cell| {
                                hal::place::place(
                                    ip,
                                    usbmenu::BlockHdIo {
                                        cell,
                                        write_ok: disk_write,
                                    },
                                )
                                .ok()
                                .map(|io| (cell, io))
                            }) {
                                Some((cell, io)) => {
                                    m.dev.media.ide_io[0] = Some(io);
                                    link.bhd = Some(usbmenu::BlockHd::new(cell, disk_write));
                                    opened = true;
                                    note(
                                        t,
                                        format_args!(
                                            "IDE hard disk: new block path (mirror + write ring + read-ahead)\n"
                                        ),
                                    );
                                }
                                None => say(
                                    t,
                                    format_args!(
                                        "HdBlock: cannot allocate memory - using the old cache path\n"
                                    ),
                                ),
                            }
                        }
                        _ => say(
                            t,
                            format_args!(
                                "HdBlock: cannot allocate memory - using the old cache path\n"
                            ),
                        ),
                    },
                    Err(e) => say(
                        t,
                        format_args!("HdBlock: open failed ({e:?}) - using the old cache path\n"),
                    ),
                }
            }
            if !opened {
                link.hard = Some(usbmenu::HardDisk::open(
                    core::str::from_utf8(&buf[..pl]).unwrap_or(""),
                    disk_write,
                ));
            }
            note(
                t,
                format_args!(
                    "IDE hard disk: {path} ({sectors} sectors, {})
",
                    if disk_write { "writable" } else { WP_HINT }
                ),
            );
        } else if usbio.is_some() && vhd_cart_ok && (0..6).all(|i| ini.vhd_dir(i).is_none()) {
            // 실행 중 하드 넣기(`App::hd_connect`)와 같은 길: 이미지를 가상 하드 카트리지의 장치 2(C:)로 — 카트리지를 꽂은 뒤 아래에서 잇는다
            // (가상 하드 폴더가 있으면 9.0.23 `hd_insert` 도 거절하므로 잇지 않는다)
            vhd_img_pending = Some((pl, size));
        } else {
            say(t, format_args!("hard disk image {path} picked, but this machine has no IDE controller (needs a machine with Sunrise IDE, type 96)
"));
        }
    }
    // 묶음(zip·7z·lzh…) 안에서 고른 하드 이미지 (9.0.23 `hz_open`): 풀어 둔 메모리를 그대로 IDE·SCSI 하드(ID 0)로. 쓰기는 메모리에만 (묶음에 저장 안 함)
    if let Some((pl, img)) = extra.hard_mem.take() {
        let path = core::str::from_utf8(&extra.path_h[..pl]).unwrap_or("?");
        let sectors = (img.len() / 512) as u32;
        if (scsi_cart || m.dev.has_ide()) && link.hard.is_none() && link.bhd.is_none() && m.dev.media.ide_io[0].is_none()
            && let Some(ip) = hal::uefi::alloc_pages(t, core::mem::size_of::<shell::scsihd::ScsiDisk<'static>>() + 64, false)
            // 방금 따로 잡은 페이지(정렬 4 KiB, 크기 충분)에 한 번만 놓고 이 프로그램이 끝날 때까지 안 돌려준다 — 위의 SCSI 하드와 같은 방식
            && let Some(dirty) = scsi_dirty
            && let Ok(io) = hal::place::place(ip, shell::scsihd::ScsiDisk::new(img, sectors, true, dirty))
        {
            m.dev.media.ide.dev[0].attach(sectors);
            m.dev.media.ide.async_mode = false;
            m.dev.media.ide_io[0] = Some(io);
            note(
                t,
                format_args!(
                    "hard disk from archive {path}: {sectors} sectors in memory (changes are not saved into the archive)\n"
                ),
            );
        } else {
            say(
                t,
                format_args!(
                    "hard disk from archive {path} picked, but there is no free IDE/SCSI controller - left out\n"
                ),
            );
        }
    }
    (scsi_hd, vhd_img_pending)
}

/// 디스크·하드 잇기 3 — X86MSX 가상 하드 카트리지(슬롯 A)를 Nextor 롬에서 만들어 꽂는다. 꽂았으면(또는 고른 롬이 이미 Nextor 면) `true`
fn boot_vhd_cart(
    t: &BspToken,
    m: &mut BootM<'_>,
    ini: &Settings,
    vhd_cart: Option<u8>,
    vhd_rom: &mut Option<(&'static mut [u8], usize)>,
) -> bool {
    let mut vhd_on = false;
    if let Some(ver) = vhd_cart
        && let Some((rom, n)) = vhd_rom.take()
    {
        let nm = if ver == 3 {
            "X86MSX VHD (NEXTOR3.X)"
        } else {
            "X86MSX VHD (NEXTOR2.X)"
        };
        match (
            msx_core::vhd::build_rom(rom, n, ver == 3, ini.nextor_patch.unwrap_or(0)),
            vhdboot::make_vols(t),
        ) {
            (Some(bi), Some(vols)) => {
                if msx::insert_cart(m, ini.vhd_cart_slot(), &rom[..bi.size], Mapper::Vhd) {
                    m.dev.media.vhd.v3 = ver == 3;
                    vols.lfn = ini.vfat_lfn != Some(false);
                    m.dev.media.vhd_vols = Some(vols);
                    vhd_on = true;
                    note(
                        t,
                        format_args!(
                            "{nm}: slot A (Nextor {} banks + X86MSX driver, ports 3Ah-3Fh, patch mask {})\n",
                            bi.size / 16384 - 1,
                            ini.nextor_patch.unwrap_or(0)
                        ),
                    );
                } else {
                    say(
                        t,
                        format_args!("{nm}: this machine has no slot A - left out\n"),
                    );
                }
            }
            (None, _) => say(
                t,
                format_args!("{nm}: the Nextor ROM file is not usable - left out\n"),
            ),
            (_, None) => say(
                t,
                format_args!("{nm}: cannot allocate the virtual disk memory - left out\n"),
            ),
        }
    }
    vhd_on
}

/// 디스크·하드 잇기 4 — 미룬 하드 이미지를 가상 하드 카트리지 장치 2(C:)로, 기종 기록의 슬레이브를 IDE 슬레이브로 잇는다 (이 순서 그대로)
#[allow(clippy::too_many_arguments)]
fn boot_hd_late(
    t: &BspToken,
    m: &mut BootM<'_>,
    link: &mut IoLink,
    ini: &Settings,
    path_h: &[u8; io_svc::PATH_MAX],
    path_h2: &[u8; io_svc::PATH_MAX],
    mut vhd_img_pending: Option<(usize, u64)>,
    mut slave_boot: Option<(usize, u64)>,
    vhd_on: bool,
    disk_write: bool,
    hd2_cur: &mut shell::envrec::CStr<{ shell::envrec::HD_PATH }>,
) {
    // 시작 때 고른 하드 이미지(메뉴·기종 기록)를 가상 하드 카트리지로 잇기 (9.0.23 `hd_insert` 의 가상 하드 쪽 — 실행 중 `App::hd_connect` 와 같은 일): 장치 2(C:)에 붙이고
    // 섹터는 옛 캐시 길(`hard`)로 USB 에서 읽고 쓴다. 영상이 이미지 안 파일을 열 때는 같은 캐시를 기다려서 읽는 길(`Media::img_io` = `usbmenu::ImgReader`, 아래 `img_io_sync`)로
    if let Some((pl, size)) = vhd_img_pending.take() {
        let path = core::str::from_utf8(&path_h[..pl]).unwrap_or("?");
        match hal::uefi::alloc_pages(t, 128, false) {
            Some(buf) if vhd_on && link.hard.is_none() => {
                let buf: &'static [u8] = {
                    buf[..pl].copy_from_slice(&path_h[..pl]);
                    buf
                };
                let secs = (size / 512).min(u64::from(u32::MAX)) as u32;
                m.dev.media.vhd.img.attach(secs);
                link.hard = Some(usbmenu::HardDisk::open(
                    core::str::from_utf8(&buf[..pl]).unwrap_or(""),
                    disk_write,
                ));
                note(
                    t,
                    format_args!(
                        "X86MSX VHD: hard disk image {path} ({secs} sectors, {}) as device 2 (C:)\n",
                        if disk_write { "writable" } else { WP_HINT }
                    ),
                );
            }
            _ => say(
                t,
                format_args!(
                    "hard disk image {path} picked, but the X86MSX VHD cartridge is not available - left out\n"
                ),
            ),
        }
    }
    // 기종 기록의 슬레이브 하드 이미지 (9.0.23 `env_apply` 의 `if (h2[0] && hd_secs) hd2_insert(h2, n2, 1)`): 마스터가 붙었고(옛 캐시 길) 가상 하드 폴더가 없을 때만 — 실행 중 넣기(`hd_connect!` 의 슬레이브 쪽)와 같은 일
    if let Some((pl2, size2)) = slave_boot.take()
        && (0..6).all(|i| ini.vhd_dir(i).is_none())
        && let Some(h) = link.hard.as_mut()
        && let Some(buf) = hal::uefi::alloc_pages(t, 128, false)
    {
        let buf: &'static [u8] = {
            buf[..pl2].copy_from_slice(&path_h2[..pl2]);
            buf
        };
        let p2 = core::str::from_utf8(&buf[..pl2]).unwrap_or("");
        let secs2 = (size2 / 512).min(u64::from(u32::MAX)) as u32;
        h.open_slave(p2);
        m.dev.media.ide.dev[1].attach(secs2);
        m.dev.media.ide.async_mode = true;
        hd2_cur.set(p2.as_bytes());
        note(
            t,
            format_args!(
                "IDE slave hard disk: {p2} ({secs2} sectors, {})\n",
                if disk_write { "writable" } else { WP_HINT }
            ),
        );
    }
}

/// `boot_cur` 가 읽는 값 묶음 — 메뉴를 거쳐 정해진 부팅 설정(기종 이름·장치 켜짐·MIDI 음원·마우스 포트·키 배열 …)과 읽은 설정 `ini`
struct BootCur<'a> {
    ini: &'a Settings,
    midi_cfg: shell::midicfg::MidiCfg,
    midi_synth: u8,
    /// SoundFont 이름을 폴더 목록에서 처음 나온 것으로 정했는가 / 그 파일을 실제로 읽어 봤는가
    sf_auto: bool,
    sf_tried: bool,
    sf_buf: &'a [u8],
    sf_len: usize,
    name: &'a str,
    mouse_port_cfg: i8,
    key_layout: u8,
    makoto: bool,
    dual_psg: bool,
    hbi55: bool,
    rs232: bool,
    music: bool,
    scsi: Option<u8>,
    net_cart: bool,
    net_plan: &'a settings::NetPlan,
    mmedia_cart: bool,
    vhd_cart: Option<u8>,
    ath_ini: &'a Option<shell::wifiwin::Ath10kIni>,
    prn: &'a Prn,
    gfx9000: bool,
    fm_towns: bool,
}

/// 기종 원래 VDP (0 TMS9918 · 1 V9938 · 2 V9958 · 3 V9968) — 옵션>화면 VDP 종류 줄이 "기종 VDP" 칩에 이름으로 보임
fn vdp_own_of<O: msx::IoObserver>(m: &msx_core::machine::Machine<'_, msx::Msx<'_, O>>) -> u8 {
    use msx_core::vdp::VdpKind as K;
    match m.dev.video.vdp_base {
        K::Tms9918 => 0,
        K::V9938 => 1,
        K::V9958 => 2,
        K::V9968 => 3,
    }
}

/// 지금 설정 (자동 저장·창의 "설정 저장"이 통째로 씀)을 읽은 설정에서 시작해 부팅에서 정해진 값으로 덮어 만든다 (`main_loop` 앞쪽을 옮긴 것).
fn boot_cur(c: BootCur<'_>) -> Settings {
    let BootCur {
        ini,
        midi_cfg,
        midi_synth,
        sf_auto,
        sf_tried,
        sf_buf,
        sf_len,
        name,
        mouse_port_cfg,
        key_layout,
        makoto,
        dual_psg,
        hbi55,
        rs232,
        music,
        scsi,
        net_cart,
        net_plan,
        mmedia_cart,
        vhd_cart,
        ath_ini,
        prn,
        gfx9000,
        fm_towns,
    } = c;
    // 지금 설정 (자동 저장·창의 "설정 저장"이 통째로 씀). 3차 A: 읽은 설정에서 시작한다 — 아래에서 따로 정하지 않는 키
    // (Cart1Special 의 일반 종류·FirmwareSwitch·VideoOut·MidiSynth·SoundFont·LogBoot·UsbMenu·최근 파일 …)가 저장할 때 사라지지 않게
    let mut cur = *ini;
    cur.video = ini.video; // 화면 효과 설정 (창에서 바꾸면 그 값으로)
    cur.midi = midi_cfg; // MIDI 기계 줄 (MIDI 믹서에서 바꾸면 그 값으로)
    if midi_cfg.devs.seen {
        cur.midi_synth = Some(midi_synth); // 9.0.23 `settings_flush`: 첫 기계를 따라 다시 정한 방식(`midi_ui_from_bus`)을 MidiSynth 로
    }
    if sf_auto && sf_tried {
        cur.set_sound_font(sf_name_str(sf_buf, sf_len)); // 9.0.23 `sf_load_slot`: 고른 첫 .sf2 가 SoundFont 이름이 되어 저장됨
    }
    cur.set_machine(name);
    // (기록이 없는 turbo R 의 마우스 포트 1 은 위 `env_boot` 가 `ini.mouse_port` 로 정함 — 9.0.23 `env_apply`)
    cur.mouse_port = Some(mouse_port_cfg);
    cur.key_layout = Some(key_layout);
    cur.audio_out = ini.audio_out;
    cur.makoto = (ini.makoto.is_some() || makoto).then_some(makoto);
    cur.dual_psg = (ini.dual_psg.is_some() || dual_psg).then_some(dual_psg);
    cur.hbi55 = (ini.hbi55.is_some() || hbi55).then_some(hbi55);
    cur.music_module = (ini.music_module.is_some() || music).then_some(music);
    cur.rs232 = (ini.rs232.is_some() || rs232).then_some(rs232);
    cur.scsi = (ini.scsi.is_some() || scsi.is_some()).then(|| scsi.unwrap_or(0));
    // 네트워크 카트리지 종류·스위치 (옮긴 것이면 x86wifi 168 로 — 9.0.23 은 settings_changed 로 다음 저장 때 씀)
    cur.net = (ini.net.is_some() || net_cart).then_some(
        // 합친 카트리지: 읽은 값(159 또는 168)을 그대로 되씀
        match (net_cart, net_plan.slot) {
            (true, Some(0)) => net_plan.kind as u8,
            _ => 0,
        },
    );
    if net_cart || ini.net_wired_on.is_some() || ini.net_wifi_on.is_some() {
        cur.net_wired_on = Some(net_plan.wired_on); // 카트리지가 없어도 스위치는 그대로 (실행 중 꽂는 카트리지가 쓸 호스트를 시작 때 미리 켬 — `NetPlan::host_wanted`)
        cur.net_wifi_on = Some(net_plan.wifi_on);
    }
    cur.net_wifi_mem = ini.net_wifi_mem;
    cur.mmedia = (ini.mmedia.is_some() || mmedia_cart).then_some(mmedia_cart);
    cur.vhd = (ini.vhd.is_some() || vhd_cart.is_some()).then(|| vhd_cart.or(ini.vhd).unwrap_or(0));
    for i in 0..6 {
        if let Some(d) = ini.vhd_dir(i) {
            cur.set_vhd_dir(i, d);
        }
        cur.vhd_size[i] = ini.vhd_size[i];
    }
    (cur.nextor_patch, cur.vfat_lfn) = (ini.nextor_patch, ini.vfat_lfn);
    (
        cur.net_manual,
        cur.net_ip,
        cur.net_mask,
        cur.net_gw,
        cur.net_dns,
        cur.net_boot_wait,
    ) = (
        ini.net_manual,
        ini.net_ip,
        ini.net_mask,
        ini.net_gw,
        ini.net_dns,
        ini.net_boot_wait,
    );
    // 무선 주소: 파일에 없으면 예전에 같이 쓰던 값을 옮겨 받는다
    let from = if ini.net_w_manual.is_some() {
        (ini.net_w_manual, ini.net_w_ip, ini.net_w_mask, ini.net_w_gw, ini.net_w_dns)
    } else {
        (ini.net_manual, ini.net_ip, ini.net_mask, ini.net_gw, ini.net_dns)
    };
    (cur.net_w_manual, cur.net_w_ip, cur.net_w_mask, cur.net_w_gw, cur.net_w_dns) = from;
    // 무선: 설정에 접속할 공유기가 없으면 `DRVATH10K.INI` 의 SSID·PASS 를 쓴다(9.0.23 시험 방식)
    if cur.net_ssid().is_none()
        && let Some(a) = ath_ini.as_ref()
        && let (Some(s), Some(p)) = (a.ssid(), a.pass())
    {
        cur.set_net_ssid(s);
        cur.set_net_pass(p);
    }
    cur.prn_mode = (ini.prn_mode.is_some() || prn.mode != 0).then_some(prn.mode);
    cur.prn_preview = (ini.prn_preview.is_some() || prn.preview != 1).then_some(prn.preview);
    cur.hd_block = ini.hd_block;
    cur.slot_expand = ini.slot_expand;
    cur.mp4_fast = ini.mp4_fast;
    cur.mp4_skip_nonref = ini.mp4_skip_nonref;
    cur.gfx9000 = (ini.gfx9000.is_some() || gfx9000).then_some(gfx9000);
    cur.fm_towns = ini.fm_towns.or(fm_towns.then_some(2));
    cur.key_remap = ini.key_remap;
    cur.shortcuts = ini.shortcuts;
    cur.input = ini.input; // 입력 장치 설정(조이스틱·마우스) — 창에서 바꾸면 그 값으로
    cur.language = (ini.language.is_some() || lang::get() != 0).then(lang::get);
    cur
}

/// `boot_cart_need` 가 읽는 값 묶음 — 고른 카트리지 롬과 켜진 특수 카트리지·장치
struct BootNeed<'a> {
    /// 메뉴·시험용으로 고른 슬롯 A 롬: (크기, 매퍼 또는 아직 못 다루는 매퍼 이름)
    cart: Option<(usize, Result<Mapper, &'a str>)>,
    gfx9000: bool,
    hbi55: bool,
    rs232: bool,
    music: bool,
    net_cart: bool,
    net_plan: &'a settings::NetPlan,
    mmedia_cart: bool,
    vhd_cart: Option<u8>,
    scsi: Option<u8>,
}

/// 카트리지 칸에 올릴 롬·특수 카트리지가 차지할 바이트 수 — 기계 메모리(`boot_machine_build`)를 잡을 때 더한다 (`main_loop` 앞쪽을 옮긴 것).
fn boot_cart_need(n: BootNeed<'_>) -> usize {
    let BootNeed {
        cart,
        gfx9000,
        hbi55,
        rs232,
        music,
        net_cart,
        net_plan,
        mmedia_cart,
        vhd_cart,
        scsi,
    } = n;
    let picked = match cart {
        Some((n, Ok(mp))) => msx::cart_bytes(mp, n),
        _ => 0,
    };
    picked
        + if gfx9000 {
            msx::cart_bytes(Mapper::Plain, GFX9000_ROM)
        } else {
            0
        }
        + if (hbi55 || rs232) && cart.is_none() {
            msx::cart_bytes(Mapper::Hbi55, SLOT_A_SPECIAL_ROM)
        } else {
            0
        }
        + if music && cart.is_none() {
            msx::cart_bytes(Mapper::Plain, MUSIC_ROM_MAX)
        } else {
            0
        }
        + if net_cart {
            net_plan
                .insert_slot(cart.is_some())
                .into_iter()
                .count()
                * msx::cart_bytes(Mapper::Net, SLOT_A_SPECIAL_ROM)
        } else {
            0
        }
        + if mmedia_cart && cart.is_none() {
            msx::cart_bytes(Mapper::Mmedia, SLOT_A_SPECIAL_ROM)
        } else {
            0
        }
        + if vhd_cart.is_some() {
            msx::cart_bytes(Mapper::Vhd, vhdboot::ROM_MAX)
        } else {
            0
        }
        + match scsi.and_then(scsi_cart_spec) {
            Some((mp, n)) if cart.is_none() => msx::cart_bytes(mp, n),
            _ => 0,
        }
}

/// 특수 카트리지 표의 빈 플래시 카트리지(`Cart1Special=160` 등)가 쓸 바이트 수 — 칩 크기(8·16 MiB)가 실행 중 카트리지 여유보다 커서 따로 더한다 (`main_loop` 앞쪽을 옮긴 것)
fn boot_sp_flash(ini: &Settings) -> usize {
    (0..msx::CART_SLOTS)
        .filter_map(|n| ini.cart_special[n])
        .filter_map(|v| msx_core::spcat::by_kind(msx_core::spcat::kind_from_setting(i32::from(v))))
        .filter(|sp| sp.how == msx_core::spcat::SPK_FLASH)
        .filter_map(|sp| Mapper::from_number(sp.arg as u32))
        .map(|mp| msx::cart_bytes(mp, 0))
        .sum()
}

#[allow(unused_assignments)]
// 알림 매크로가 쓴 값을 다음 프레임에서 읽는 경로가 매크로 펼침에 따라 달라 보임
/// 꽂혀 있던 디스크·카세트 하나 — 기종을 바꿔도 남는다 (9.0.23 `disks_reinsert`·`msx_tape_insert`). 버퍼는 한 번 잡아 계속 씀
struct CarryFile {
    on: bool,
    wp: bool,
    path: [u8; io_svc::PATH_MAX],
    len: usize,
    buf: Option<&'static mut [u8]>,
    size: usize,
}

impl Default for CarryFile {
    fn default() -> Self {
        Self {
            on: false,
            wp: false,
            path: [0; io_svc::PATH_MAX],
            len: 0,
            buf: None,
            size: 0,
        }
    }
}

impl CarryFile {
    fn keep(&mut self, t: &BspToken, data: Option<&[u8]>, path: &[u8], wp: bool) {
        self.on = false;
        let Some(data) = data else { return };
        if self.buf.as_ref().is_none_or(|b| b.len() < data.len()) {
            self.buf = hal::uefi::alloc_pages(t, data.len().max(1), false);
        }
        let Some(b) = self.buf.as_deref_mut() else {
            return;
        };
        b[..data.len()].copy_from_slice(data);
        (self.on, self.wp, self.size) = (true, wp, data.len());
        self.len = path.len().min(self.path.len());
        self.path[..self.len].copy_from_slice(&path[..self.len]);
    }

    /// 기계에 다시 꽂을 새 버퍼(`room` 바이트 이상)에 옮겨 담은 것
    fn copy(&self, t: &BspToken, room: usize) -> Option<&'static mut [u8]> {
        let src = self.buf.as_deref().filter(|_| self.on)?;
        let b = hal::uefi::alloc_pages(t, room.max(self.size).max(1), false)?;
        b[..self.size].copy_from_slice(&src[..self.size]);
        Some(b)
    }
}

/// 기종을 바꿀 때 앞 세션에서 다음 세션으로 넘기는 것: 고른 기종, 꽂혀 있던 매체, 다시 시작하면 안 되는 장치(화면·일꾼 코어·펌웨어 키보드와 볼륨)
#[derive(Default)]
struct Carry {
    machine: Option<&'static str>,
    disk: [CarryFile; 2],
    tape: CarryFile,
    screen: Option<BootScreen>,
    pool: Option<(bool, [bool; JOIN_SLOTS])>,
    ps2: Option<hal::uefi::ps2::Ps2Info>,
    /// 넘겨받은 USB 와 네트워크 손잡이 (돌려주고 다시 받을 수 없어 그대로 씀)
    usbio: Option<io_boot::Storage>,
    net: Option<io_boot::NetProxy>,
    fwv: Option<&'static mut fwvol::FwVols>,
    /// 기종을 바꿔도 이어 쓰는 MIDI 음원
    midi: Option<MidiCarry>,
    /// 기종을 바꿀 때의 MIDI 설정 (기계 줄·기종별 기록, GS 기종 번호, 음원 방식) — 설정 파일 저장이 실패했어도 새 기종이 이 값으로 켜지게 (2026-12-28)
    midi_cfg: Option<(shell::midicfg::MidiCfg, Option<u8>, Option<u8>)>,
    /// 같은 기종 다시 시작(VDP 종류 바꿈)이면 참: 기종이 바뀐 것이 아니라서 `hd` 의 하드 이미지(마스터·슬레이브)를 이어 켬
    same: bool,
    hd: [shell::envrec::CStr<{ shell::envrec::HD_PATH }>; 2],
}

/// 켜서 끝낼 때까지 한 번. 기종을 바꾸려고 나왔으면 `true`
fn main_loop(t: &BspToken, tsc_hz: u64, carry: &mut Carry) -> bool {
    note(t, format_args!("TSC {} MHz\n", tsc_hz / 1_000_000));
    let Some(BootIni {
        mut pers,
        scsi_dirty,
        vol,
        mut ini,
        sc_moved,
        mut sc_file_last,
        fw_turbor,
    }) = boot_ini(t, carry.usbio.take(), tsc_hz)
    else {
        return false;
    };
    // 메뉴에서 다른 기종을 골라 다시 켠 것이면 기종별 기록 적용 때 이전 기종의 가상 하드·하드 이미지를 이어받지 않는다 (9.0.23 `env_apply` 의 `changed`)
    let same_restart = core::mem::take(&mut carry.same);
    let keep_hd = core::mem::take(&mut carry.hd);
    let machine_changed = shell::envrec::EnvStore::machine_changed(carry.machine.is_some(), same_restart);
    if let Some(n) = carry.machine.take() {
        ini.set_machine(n); // 설정을 못 썼어도(읽기 전용 USB) 고른 기종으로
    }
    // 기종을 바꿔 다시 켠 것이면 MIDI 설정은 메모리로 넘어온 것을 쓴다 (파일 저장이 실패했어도 옛 값으로 돌아가지 않게)
    if let Some((m, set, syn)) = carry.midi_cfg.take() {
        (ini.midi, ini.sc55_set, ini.midi_synth) = (m, set, syn);
    }
    // 예전 시험용 표식 파일이 있나 (시험판 전용 — 제품판은 설정 파일만)
    let mut fw_rd = |p: &str, b: &mut [u8]| vol.as_ref().and_then(|v| v.read(t, p, b).ok());
    let Some(BootMachine {
        name,
        mut spec,
        cfg_file,
    }) = boot_machine(t, &vol, &ini, fw_turbor)
    else {
        return false;
    };
    titleboot::set_name(name); // 타이틀의 무지개 글자 아래에 기종 이름
    // 기종별 설정 (9.0.23 `env_apply`, 대조 점검 3번): 이 기종의 기록이 있으면 슬롯 확장·마우스 포트·반전·잠금·가상 하드·특수 카트리지·하드 이미지·배터리 백업을 그 값으로
    // (설정 파일의 `SlotExpand`·`Cart<n>Special` 은 읽기만 하고 효과 없음 — 특수 카트리지는 비운 뒤 기록에서만 다시 꽂는다). 기록이 없는 turbo R 은 마우스 포트 1
    let env_boot_state = env_boot(
        &mut *pers.envs,
        &mut ini,
        name,
        machine_changed,
        spec.prof.trpause,
        if same_restart {
            [keep_hd[0].as_str(), keep_hd[1].as_str()]
        } else {
            ["", ""]
        },
    );
    // 시험용 카트리지 (시험판 전용, 읽기만): CART1.ROM(매퍼 자동 판별) → 없으면 SOUNDTEST.ROM(Konami SCC)
    let cart_buf = hal::uefi::alloc_pages(t, CART_MAX, false).unwrap_or_default();
    let mut pick_name = [0u8; io_svc::PATH_MAX]; // 드라이브 A 이미지의 경로 (부팅 때는 비어 있고 F10 으로 넣으면 채움)
    #[allow(unused_mut)]
    let mut cart: Option<(&str, usize, Result<Mapper, &str>)> = None;
    // USB 는 늘 직접 다룬다(넘겨받기). 못 넘겨받으면 알리고 펌웨어 USB 로 계속. 끄는 길(`UsbIo=0`)과 안전 모드는 시험판에만
    // 예외 한 번: USB 늘리기 창에서 "다시 시작"을 고른 다음 부팅은 펌웨어 USB 로 켜고 그 창을 연다
    let grow_flag = hal::uefi::nv::take_grow(t);
    let grow_boot = grow_flag != 0;
    // USB 를 넘겨받기 전에 크기를 읽어 둔다: 안 늘린 USB 면 늘리기 창을 저절로 띄움 (2026-12-22 마스터님)
    growio::peek(t, grow_flag == 2);
    if grow_boot {
        bootlog::rec_now(format_args!("usb grow boot: flag {grow_flag}, sizes {:?}", growio::sizes()));
    }
    let usbio_wanted = !grow_boot;
    // 마우스 포트 설정은 펌웨어로 읽을 수 있을 때(넘겨받기 전)에 읽어 둔다
    // 믹서·PC 키보드 배열 (S2c — 설정 파일에 없으면 9.0.23 프런트엔드 기본: 칩 100·키 클릭 60·마스터 70, 한국 배열)
    let mut mixer = Mixer::from_settings(&ini);
    let key_layout = ini.key_layout.unwrap_or(KL_KR);
    // 진단 기록 (S2e-1, 9.0.23 LogDiag — 시험판 전용): 켜면 LOG\DIAG.TXT 에 씀(옵트인)
    let hd_block = ini.hd_block == Some(true); // IDE 하드디스크를 새 저장장치 구조로 (`HdBlock=1`, R4c)
    let prn = Prn::new(t, ini.prn_mode.unwrap_or(0), ini.prn_preview.unwrap_or(1)); // 프린터 모음 (출력 `PrnMode`, 인쇄 뒤 미리보기 팝업 `PrnPreview` 9.0.23 기본 1)
    // 특수 카트리지 설정 값은 표의 종류에서 9.0.23 `sp_code` 로 (`settings::*_KIND`)
    let dv = BootDevices::from_ini(&ini); // 장치 켜짐 값 (롬을 읽은 뒤 아래에서 지역 값으로 푼다)
    // 네트워크 계획·무선 파일·호스트 설정은 `boot_net` 이 정한다 (펌웨어 길로 읽을 수 있을 때, USB 를 넘겨받기 전)
    let BootNet {
        ath_ini,
        net_plan,
        wifi_off,
        net_cart,
        net_setup,
        mut wifi_cards,
        wifi_pc,
    } = boot_net(t, &vol, &mut ini, tsc_hz);
    // 소리·터치패드·기종 드라이버 블록 (USB 를 넘겨받기 전 `vol` 로 한 번만 읽는다 — 블록 폴더가 없으면 아무 일도 안 하고 붙박이 코드가 그대로 맡는다)
    if let Some(v) = vol.as_ref() {
        drvboot::boot_blocks(t, v, tsc_hz);
    }
    // 화면 언어 (S2e-3, 9.0.23 Language — 없으면 한국어)
    lang::set(ini.language.unwrap_or(0));
    // `MousePort` 가 없으면 9.0.23 처럼 마우스 없음(`mouse_port` = 0 → -1) — turbo R 만 아래(기종을 정한 뒤)에서 포트 1
    let mouse_port_cfg = ini.mouse_port.unwrap_or(-1);
    bootlog::diag_stage("rom.preread");
    let BootRoms {
        mut moon_rom,
        mut makoto_rom,
        music_rom,
        gouda_rom,
        net_rom,
        mut mm_rom,
        vhd_ver,
        mut vhd_rom,
    } = BootRoms::read(t, &vol, &mut fw_rd, &mut spec, &ini, &dv, net_cart);
    let BootDevices {
        music,
        hbi55,
        rs232,
        scsi,
        dual_psg,
        makoto,
        gfx9000,
        mmedia_cart,
        fm_towns,
    } = dv;
    // 소프트웨어 MIDI 음원 방식 (9.0.23 MidiSynth: 0 끔 · 1 FM · 2 SoundFont · 3 MT-32/CM-32L · 4 SC-55) 과 필요한 롬·SoundFont
    // 키가 없으면 9.0.23 처럼 SoundFont(`midi_synth = GM_SF2`) — SoundFont 가 없으면 음원이 FM 으로 내려감(`midi_synth_apply`·`Gm5::set_mode`)
    let mut midi_synth = ini.midi_synth.unwrap_or(2);
    // MIDI 기계 틀 (E-18, 9.0.23 `MidiDev` 줄 — 없으면 `MidiOutMode`·`MidiSynth` 에서 기계 하나): 꽂힌 기계가 쓰는 롬·SoundFont 를 모두 읽는다
    let midi_cfg = ini.midi;
    if midi_cfg.devs.seen {
        midi_synth = midi_cfg.synth_of_first(midi_synth); // 9.0.23 ini 끝 `midi_ui_from_bus`: 방식(저장하는 MidiSynth)은 첫 기계를 따름
    }
    // SoundFont 파일: `SoundFont=` 가 없으면 9.0.23 `sf_load_slot` 처럼 `MidiSound\SoundFont` 폴더 목록에서 처음 나오는 .sf2 (MT-32 용 제외).
    // 폴더 목록을 못 읽으면(부팅 볼륨 없음) 예전처럼 TimGM6mb.sf2 를 찾아봄
    let mut sf_auto_buf = [0u8; settings::NAME_MAX];
    let mut sf_auto = false;
    let mut sf_ini_buf = [0u8; settings::NAME_MAX]; // 설정의 이름을 복사해 둔다 — `ini` 를 빌려 쥐고 있으면 기종을 바꿀 때 기종별 기록을 `ini` 에 적용할 수 없음
    let sf_name0: &str = match ini.sound_font() {
        Some(n) => {
            sf_ini_buf[..n.len()].copy_from_slice(n.as_bytes());
            core::str::from_utf8(&sf_ini_buf[..n.len()]).unwrap_or("")
        }
        None => {
            let mut n = 0usize;
            let mut pick = |nm: &str, dir: bool| {
                if n == 0 && nm.len() <= sf_auto_buf.len() && shell::midicfg::sf_auto_pick(nm, dir)
                {
                    sf_auto_buf[..nm.len()].copy_from_slice(nm.as_bytes());
                    n = nm.len();
                }
                n == 0
            };
            let listed = match vol.as_ref() {
                Some(v @ BootVol::Usb(_)) => {
                    v.list("\\MidiSound\\SoundFont", &mut pick).then_some(())
                }
                _ => hal::uefi::file::boot_device_handle(t)
                    .and_then(|h| hal::uefi::sfs::Vol::open(t, h))
                    .map(|sv| {
                        sv.list("\\MidiSound\\SoundFont", |nm, dir, _, _| pick(nm, dir));
                    }),
            };
            sf_auto = n > 0;
            match core::str::from_utf8(&sf_auto_buf[..n]) {
                Ok(s) if !s.is_empty() => s,
                _ if listed.is_some() => "",
                _ => DEFAULT_SF,
            }
        }
    };
    // 지금 고른 SoundFont 파일 이름 — MIDI 탭의 롬 · 음원 풀다운이 실행 중에 바꾼다 (읽는 곳은 `sf_name_str(&sf_buf, sf_len)`)
    let mut sf_buf = [0u8; settings::NAME_MAX];
    let sf_len = sf_name0.len().min(sf_buf.len());
    sf_buf[..sf_len].copy_from_slice(&sf_name0.as_bytes()[..sf_len]);
    let mut midi_assets = shell::midiload::MidiLoad::new();
    midi_assets.set_mt_model(midi_cfg.mt_model()); // 자동으로 찾을 때 먼저 볼 묶음 (기계 설정이 CM-32L·CM-64 면 CM-32L 롬)
    midi_assets.set_choice(ini.mt_rom().0, ini.mt_rom().1, ini.sc55_set.unwrap_or(0)); // 설정의 MT-32 롬 파일·SC-55 묶음 (MIDI 탭 롬 풀다운이 고른 것)
    // 코어가 모자라면 무거운 롬 음원은 켜지 않음 (이 시각엔 일꾼을 아직 안 띄웠으므로 코어 수로 어림 — `shell::midibudget`)
    let (mut midi_want, midi_cut) = shell::midibudget::plan(
        midi_cfg.rom_codes(midi_synth),
        ini.sc55_set.unwrap_or(0),
        shell::midibudget::estimate_workers(rt_sched::uefi::cpu_count(t).map(|(_, enabled)| enabled)),
    );
    if midi_cut[0] != 0 {
        say(t, format_args!("MIDI: not enough spare cores - heavy ROM synths left out (codes {:?})\n", midi_cut));
    }
    // 기종을 바꿔 다시 켠 것이면 지난 기종의 MIDI 음원을 이어 쓴다 — 고르기가 같은 음원은 롬을 다시 읽지 않음
    let mut midi_keep = carry.midi.take().unwrap_or_default();
    let mut midi_spare = midi_keep.fit(
        &mut midi_want,
        MidiCarry::mt_key(ini.mt_rom()),
        ini.sc55_set.unwrap_or(0),
        machine_hash(sf_name_str(&sf_buf, sf_len)),
        machine_hash(ini.gs_sound_font().unwrap_or("")),
    );
    if midi_keep.gm.is_some() {
        note(t, format_args!("MIDI: synths kept from the last machine (ROM reads left {:?})\n", midi_want));
    }
    if midi_want.iter().any(|&c| c >= 2)
        && let Some(v) = vol.as_ref()
    {
        // 시작 때 읽기: 아직 기계가 안 돌고 있어 끝까지 한꺼번에 (실행 중 읽기와 같은 진행자 — `shell::midiload`)
        midi_assets.start(&midi_want);
        let (mut src, mut al, mut say_fn) =
            (FwSrc(v, t), MidiAlloc(t), |a: core::fmt::Arguments<'_>| {
                say(t, a)
            });
        midi_assets.run_all(&mut shell::midiload::Cx {
            src: &mut src,
            al: &mut al,
            say: &mut say_fn,
            sf_name: sf_name_str(&sf_buf, sf_len),
            gs_name: ini.gs_sound_font().unwrap_or(""),
        });
    }
    // USB 그림·글꼴 (D 묶음 U-16·U-20, 9.0.23 icons_load·badges_load·fx_startup): \Icons\*.png, 설정 Font= → \fonts\*.x8f
    if let Some(v) = vol.as_ref() {
        usbart::load_icons(t, v);
        usbart::load_font(t, v, &ini.font);
        usbart::load_uifont(t);
    }
    let kept_usb = vol.and_then(BootVol::into_storage); // 기종을 바꿔 다시 켠 것이면 넘겨받은 USB 를 그대로
    // ---- 화면 (S2b: USB 고르기 창이 이 화면 위에 뜨므로 기계보다 먼저 준비)
    // 9.0.23 순서(A묶음 P4): 모든 장치 연결(`connect_all`)이 먼저 — 그래야 외장 그래픽·HDMI 의 GOP 도 나타난다 — 그 다음 GOP 목록을 만들어 하나 고른다.
    // (넘겨받기를 안 하는 길에서 `connect_all` 을 여기서 한 번만 부르고, 넘겨받은 뒤에는 다시 부르지 않는다.)
    let Some(BootScreen {
        gop,
        vsync,
        mn,
        back,
        mut scr,
        mut video,
        icons,
        wc_pages,
        direct,
        blt_us,
        copy_us,
        mm_w,
        mm_h,
        vid_outs,
    }) = carry.screen.take().or_else(|| boot_screen(t, &ini, tsc_hz))
    else {
        return false;
    };

    // USB 넘겨받기: 카트리지 고르기가 필요하므로 기계 메모리를 잡기 전에 한다. `connect_all` 은 여기서 한 번만 —
    // 넘겨받은 뒤에 다시 부르면 펌웨어가 컨트롤러를 도로 가져간다.
    let mut link = IoLink::new(); // 입출력 연결 묶음 (fwv·hard·bhd·disk_sync·cap_scratch·usb_ejected)
    let mut usbio: Option<io_boot::Storage> = kept_usb; // 넘겨받은 USB 저장소 — `App` 밖의 지역 변수(옮겨지지 않는 자리)
    let mut early_connect = true; // `connect_all` 은 위 GOP 목록 만들기 앞에서 이미 불렀다
    let mut extra = usbmenu::Extra::default(); // 부팅에서 이을 하드 이미지(기종별 기록)
    let pick_name_b = [0u8; io_svc::PATH_MAX]; // 지금 드라이브 B 에 든 이미지의 경로(F9 교체 때 저장 동기화를 다시 만들 때 쓴다)
    // 가상 하드 되쓰기 상태: 마지막 쓰기 개수·그 변한 때, 쓴 것이 쌓이기 시작한 때, 마지막 소리가 난 때, 실패 뒤 다시 해 볼 때 (TSC)
    let (mut vhd_seq, mut vhd_seq_at, mut vhd_dirty_since, mut vhd_sound_at, mut vhd_retry_at) =
        (0u32, 0u64, 0u64, 0u64, 0u64);
    let mut rtc_last = 0u64; // PC 시계를 MSX RTC 에 마지막으로 맞춰 본 TSC (0 = 아직 — 첫 프레임에 무조건 맞춤)
    let mut ntp_said = 0u8; // 인터넷 시간 결과를 진단 기록에 남긴 상태 (같은 결과는 한 번만)
    let mut stick_out = false; // 부팅 USB 메모리가 빠져 있는가 (바뀔 때 알림)
    if usbio_wanted && usbio.is_none() && carry.pool.is_none() {
        // 실기 미검증 길(A묶음 P2): 멈춰도 마지막 단계가 남게 위험 단계로 표시하고, 넘겨받는 동안은 펌웨어 파일 쓰기를 끈다.
        bootlog::diag_stage_risky("usbio.take");
        bootlog::diag_fs_busy(false);
        usbio = try_usbio(t, tsc_hz, net_setup);
        wifi_card_started(&mut wifi_cards);
        if usbio.is_none() {
            bootlog::diag_fs_busy(true); // 못 넘겨받았거나 돌려받았다 — 펌웨어 USB 가 그대로
        } else {
            bootlog::late_begin(); // 이 뒤 기록 파일은 IO 코어 파일 서비스로 (시험판 전용, 제품판은 빈 함수)
        }
        bootlog::diag_stage("usbio.done");
        usbmenu::bootlog_save(usbio.as_mut(), tsc_hz); // 넘겨받는 동안 쌓인 줄(xHCI·무선·PCI 랜)을 파일로 (시험판 전용)
    }
    // 펌웨어 길 (A묶음 G4·G5): 넘겨받기를 안 했거나(`UsbIo=0`, 기본) 못 했으면, F10 메뉴의 파일 고르기 창이 쓸 펌웨어 볼륨(SimpleFS, exFAT 은 BlockIo 폴백)을 훑어 둔다.
    // 키보드(PS/2·펌웨어 USB)도 여기서 먼저 시작한다(아래 키보드 단계에서 다시 시작하지 않음).
    let mut pre_ps2: Option<hal::uefi::ps2::Ps2Info> = carry.ps2;
    if usbio.is_none() {
        bootlog::note_no_io_core(); // 기록 머리에 "끝낼 때만 저장" 한 줄 (시험판 전용, 제품판은 빈 함수)
        // 펌웨어 USB 로 계속하는 길의 단계 (1번 노트북 12/18 기록: usbio.done → mp 사이 7.5 초가 이 구간 — 어디서 걸리는지 보려고)
        bootlog::diag_stage("fw.connect");
        if !early_connect {
            hal::uefi::connect_all(t);
            early_connect = true;
        }
        bootlog::diag_stage("fw.ps2");
        let p2 = carry.ps2.unwrap_or_else(|| hal::uefi::ps2::start(t));
        pre_ps2 = Some(p2);
        bootlog::diag_stage("fw.kbd");
        let nk = hal::uefi::usbkbd::scan(t);
        bootlog::diag_stage("fw.vol");
        link.fwv = carry
            .fwv
            .take()
            .or_else(|| fwvol::FwVols::scan(t, p2.present).filter(|f| f.count() > 0));
        match link.fwv.as_ref() {
            Some(f) => note(
                t,
                format_args!(
                    "fwvol: {} firmware volume(s) ({} SimpleFS, {} raw exFAT/FAT), keyboard: PS/2 {}, USB {}\n",
                    f.count(),
                    f.n_sfs,
                    f.n_raw,
                    p2.present,
                    nk
                ),
            ),
            None => say(t, format_args!("fwvol: no firmware volume\n")),
        }
    }
    // 넘겨받은 USB 에는 늘 쓴다(SRAM·스크린샷·상태·가상 하드·디스크·하드 이미지 되쓰기). 펌웨어 길은 디스크 이미지를 되돌려 쓰지 않음
    let disk_write = usbio.is_some();
    if disk_write {
        io_boot::allow_writes();
    }
    // X86MSX 가상 하드: 꽂아 두었던 슬롯에 꽂는다(기본은 실행 중 꽂을 때 쓰는 뒤쪽 빈 슬롯). 슬롯 A 면 다른 특수 카트리지가 있거나 슬롯 A 에 롬이 골라졌을 때, Nextor 롬을 못 읽었으면 안 꽂는다
    let vhd_cart: Option<u8> = vhd_ver.filter(|_| {
        vhd_rom.is_some()
            && (ini.vhd_cart_slot() != 0
                || (cart.is_none()
                    && !mmedia_cart
                    && !net_cart
                    && scsi.is_none()
                    && !hbi55
                    && !rs232
                    && !music
                    && !makoto
                    && !dual_psg))
    });
    if vhd_ver.is_some() && vhd_cart.is_none() {
        say(
            t,
            format_args!(
                "X86MSX VHD cartridge: left out (needs Machines\\Shared Roms\\Nextor-*.base.dat, a free slot A, and no other Cart1Special)\n"
            ),
        );
    }
    // 네트워크 호스트(IO 코어의 USB 랜·IP 스택에 요청을 넘기는 대리자): 기계가 빌려 쓰므로 기계보다 먼저 만들어 둔다
    let mut net_proxy: Option<io_boot::NetProxy> = carry
        .net
        .take()
        .or_else(|| usbio.as_mut().and_then(|s| s.take_net()));
    carry.net = net_proxy.as_ref().map(|p| p.sibling()); // 기종을 바꾸면 다음 기계가 씀
    let net_icon_h = net_proxy.as_ref().map(|p| p.sibling()); // 상태 아이콘이 연결 상태(NET_STATE)만 읽는 손잡이 (D 묶음)
    // 셸 쪽 손잡이(같은 요청 칸): 네트워크 창·인터넷 시간 맞춤(NTP, 9.0.23 `ntp_step` — `NtpOn`·`NtpTz`·`NtpServer`)이 쓴다
    let mut net_side: Option<io_boot::NetProxy> = net_proxy.as_ref().map(|p| p.sibling());
    // 선 네트워크 드라이버 (마스터님 결정 2026-11-28 2-4: 네트워크 카트리지는 그 드라이버가 동작할 때만 켬). 유선·무선은 함께 설 수 있다
    let net_drv = net_proxy
        .as_ref()
        .map_or_else(Default::default, |p| shell::cartctl::NetDrv {
            wired: p.has_wired(),
            wifi: p.is_wifi(),
        });
    // 창을 닫은 뒤 이어서 할 동작 (예: 켜기 줄이 네트워크 카트리지를 빈 슬롯에 꽂는 `Act::SpecialKind`)
    let mut pending_act: Option<Act> = (grow_boot || growio::take_ask()).then_some(Act::UsbGrow);
    let mut ntp = shell::netwin::NtpRun::new(&ini);
    // 일꾼 코어 (UI-3 V-7): 아래 `boot_pool` 이 띄운다 — USB 입출력이 쓰는 예약 코어는 빼고 최대 3 개
    // 일꾼 코어는 한 번 띄우면 계속 씀 (기종을 바꿔도 다시 띄우지 않음)
    let BootPool { par, fork, join_ok } = match carry.pool {
        Some((on, stack)) => BootPool {
            par: PoolPar { t, on },
            fork: PoolFork { t, stack },
            join_ok: stack.iter().any(|&b| b),
        },
        None => boot_pool(t, usbio.is_some()),
    };
    carry.pool = Some((par.on, fork.stack));
    // 지금 설정 (자동 저장·창의 "설정 저장"이 통째로 씀) — `boot_cur` 가 읽은 설정에서 시작해 부팅에서 정해진 값으로 덮어 만든다
    let mut cur = boot_cur(BootCur {
        ini: &ini,
        midi_cfg,
        midi_synth,
        sf_auto,
        sf_tried: midi_assets.sf_tried,
        sf_buf: &sf_buf,
        sf_len,
        name,
        mouse_port_cfg,
        key_layout,
        makoto,
        dual_psg,
        hbi55,
        rs232,
        music,
        scsi,
        net_cart,
        net_plan: &net_plan,
        mmedia_cart,
        vhd_cart,
        ath_ini: &ath_ini,
        prn: &prn,
        gfx9000,
        fm_towns,
    });
    let mut wifi_cut_at = 0u64; // 꺼진 무선 끊기를 1 초에 한 번만 (TSC)
    let mut wifi_notice = shell::wifiwin::WifiNotice::default();
    let mut rom_setup: Option<shell::netsetup::NetSetup> = None; // F2 글자 화면 설정
    // 사용자 키 배치 (S2e-2, 9.0.23 KeyRemap)
    let remap = ini.key_remap.unwrap_or([0; 256]);
    let cart_need = boot_cart_need(BootNeed {
        cart: cart.map(|(_, n, mp)| (n, mp)),
        gfx9000,
        hbi55,
        rs232,
        music,
        net_cart,
        net_plan: &net_plan,
        mmedia_cart,
        vhd_cart,
        scsi,
    });
    // 슬롯 확장 (기종별 기록의 expand — 9.0.23 `env_apply`): 카트리지 슬롯 1·2 를 서브슬롯 넷으로 나눠 카트리지 칸을 8 까지 (부팅 때 정함 — 실행 중에는 `App::expand_apply`)
    let native_sub = spec.prof.subslotted; // 기종이 원래 나눈 슬롯 (실행 중 확장을 바꿀 때 기본값을 이것에서 셈)
    if let Some(e) = ini.slot_expand.filter(|&e| e != 0) {
        match msx::expand_prof(&mut spec.prof, e) {
            Ok(()) => note(
                t,
                format_args!(
                    "slot expansion {e}: {} cartridge slot(s)\n",
                    msx::cart_layout(&spec.prof).iter().flatten().count()
                ),
            ),
            Err(why) => {
                say(t, format_args!("slot expansion {e}: {why} - ignored\n"));
                cur.slot_expand = Some(0); // 9.0.23: `msx_set_expand` 가 못 받으면 `slot_expand = 0`
            }
        }
    }
    // 9.0.23 `M->expand`(적용된 확장 상태): 0 이면 슬롯 2 에 꽂을 때 늘 리셋 (after_cart_insert 의 forced)
    let mut slot_expanded = msx::expand_state(&spec.prof) != 0;
    let pr = &spec.prof;
    note(
        t,
        format_args!(
            "machine: {} [{}] (config {}), VDP {}\n",
            pr.id,
            name,
            if cfg_file { "file" } else { "embedded" },
            pr.vdp
        ),
    );
    bootlog::diag_stage("machine.build");
    bootlog::diag_note(format_args!(
        "machine {} [{}] config {} VDP {}",
        pr.id,
        name,
        if cfg_file { "file" } else { "embedded" },
        pr.vdp
    ));
    for n in spec.missing() {
        say(t, format_args!("  missing ROM {n} (left out)\n"));
        bootlog::diag_warn(format_args!(
            "machine \"{name}\": ROM {n} is missing (left out) - the machine may not start correctly"
        ));
    }
    for ty in spec.skipped() {
        say(t, format_args!("  region type {ty} not yet (left out)\n"));
    }
    for ty in pr.unsupported() {
        say(t, format_args!("  device type {ty} not supported\n"));
    }
    // 실행 중 카트리지 넣기·바꾸기를 위해 영역 여유를 더 잡는다 (msx::RUNTIME_CART_SPARE)
    // 특수 카트리지 표의 빈 플래시 카트리지(`Cart1Special=160` 등)는 칩 크기(8·16 MiB)가 여유보다 커서 따로 더한다
    let sp_flash: usize = boot_sp_flash(&ini);
    let Some(mut m) = boot_machine_build(t, &spec, cart_need + sp_flash, &fork, join_ok) else {
        return false;
    };
    // 배터리 백업 되살리기 (9.0.23 `env_apply` 첫머리: 아이큐2000 SET SYSTEM 등 — 배터리 RTC 가 있는 기종의 RTC 블록 1~3, S1985 RAM)
    if let Some(e) = env_boot_state.cmos.as_ref() {
        if m.dev.io.rtc.on && spec.prof.cmos_battery != 0 {
            m.dev.io.rtc.regs[1..4].copy_from_slice(&e.rtc);
        }
        if m.dev.io.s1985 {
            m.dev.io.s1985_ram = e.s1985;
        }
    }
    let mut specials = shell::cartctl::Specials::new(&m); // 슬롯마다 특수 카트리지 (뺄 때 장치 끄기 — 9.0.23 `cart_special`·`ext_eject_all`)
    // C-BIOS 기종이면 X86 MIDI 롬의 "AB" 머리를 지움 (9.0.23 `x86_rom_mute_for_cbios`: `strstr_ci(machine_name, "C-BIOS")`)
    specials.set_cbios([name, spec.prof.id].iter().any(|s| {
        s.as_bytes()
            .windows(6)
            .any(|w| w.eq_ignore_ascii_case(b"C-BIOS"))
    }));
    let tape_port = !spec.prof.s1990; // 카세트 단자 (9.0.23 `tape_slot`: turbo R 은 없음)
    apply_mix(&mut m.dev, &mixer);
    // 9.0.23 `VdpCmdTiming`(기본 켬 → vdp.progressive)·`SpriteHide`·`SpriteNoLimit` (3차 A — 속성 창에서도 바꿈)
    m.dev.video.vdp.progressive = ini.vdp_cmd_timing != Some(false);
    (m.dev.video.vdp.spr_hide, m.dev.video.vdp.spr_nolimit) = (
        ini.sprite_hide == Some(true),
        ini.sprite_nolimit == Some(true),
    );
    boot_dev_audio(t, &mut m, &spec, &ini, music, &mut moon_rom);
    // 기종에 붙박인 Y8960 (FPGA MSX turbo R): 칩 메모리를 잡아 끼움 — 못 잡으면 본체 MSX-MUSIC 이 그대로 냄
    if msx::has_builtin_y8960(&m.dev) && extdev::enable_y8960(t, &mut m).is_err() {
        say(t, format_args!("Y8960: cannot allocate memory\n"));
    }
    boot_dev_cart_a(&mut m, t, &mut cur, cart, cart_buf);
    boot_dev_video(t, &mut m, &mut scr, &mut mixer, fm_towns, gfx9000);
    boot_dev_slot_a(
        t,
        &mut m,
        &mut specials,
        BootSlotA {
            music,
            hbi55,
            rs232,
            scsi,
            music_rom,
            gouda_rom,
            has_cart: cart.is_some(),
        },
    );
    let mm_usb_on = boot_dev_mmedia(
        t,
        &mut m,
        &spec,
        &ini,
        &mut mm_rom,
        mmedia_cart,
        cart.is_some(),
    );
    boot_dev_net(
        t,
        &mut m,
        &mut specials,
        BootNetIn {
            net_cart,
            net_rom,
            net_plan,
            net_drv,
            has_cart: cart.is_some(),
        },
        &mut net_proxy,
        &cur,
    );
    boot_dev_psg(t, &mut m, dual_psg, makoto, &mut makoto_rom);
    // MIDI 기계 틀 (E-18, 9.0.23 `midi_bus`): MIDI 단자가 있으면 꽂힌 기계 목록(최대 4대 — 소프트웨어 음원·USB MIDI 장치·.mid 녹음기)을 만든다.
    // 바이트는 기계마다 받는 채널·단자대로 나뉘고, 소리는 기계마다 음량·좌우·끄기(MIDI 믹서)를 거쳐 MIDI 채널로.
    // (기계 틀을 만들어 끼우는 일은 특수 카트리지를 꽂은 뒤로 미뤘다 — 아래 "MIDI 기계 틀" 블록)
    let mut midi_out = shell::midicfg::MidiOut::default();
    let mut midi_smf: Option<&'static mut [u8]> = None; // .mid 를 만들 자리 (처음 저장할 때 잡음)
    let mut midi_mix = shell::midimix::MidiMixWin::new();

    // 프린터(포트 90h/91h): 켜면 보낸 글자를 모아 끝낼 때 Printer\PRINTER.TXT/.PRN 로 저장 (쓰기 옵트인 DiskWrite)
    msx::set_printer(&mut m, prn.mode != 0);

    let (mut len_a, mut len_b) = (0usize, 0usize); // 지금 드라이브 A·B 에 든 이미지의 경로 길이(0 = 없음 — F10 으로 넣으면 채움)
    let tape_name = ([0u8; io_svc::PATH_MAX], 0usize); // 꽂은 카세트 파일 (9.0.23 `tape_path` — 상태 머리에 적음)
    let mut path_h2 = [0u8; io_svc::PATH_MAX];
    let slave_boot = boot_hd_record(
        t,
        tsc_hz,
        &mut usbio,
        &mut link.fwv,
        [env_boot_state.hd[0].as_str(), env_boot_state.hd[1].as_str()],
        &mut extra,
        &mut path_h2,
    );
    // 하드디스크 이미지(기종별 기록의 .hdd/.hdi)를 IDE 에: 컨트롤러(Sunrise IDE)가 든 기종일 때만. 섹터는 쓸 때 USB 에서 읽는다(안 기다림).
    let mut hd2_cur = shell::envrec::CStr::<{ shell::envrec::HD_PATH }>::new(); // IDE 슬레이브 이미지 경로 (9.0.23 `hd2_path`, 없으면 빈 글 — 마스터는 `media.hard()`)
    let extra_h_len = extra.hard.map_or(0, |(pl, _)| pl);
    let (scsi_hd, vhd_img_pending) = boot_hd_image(
        t,
        tsc_hz,
        &mut m,
        &mut usbio,
        &mut link,
        &mut extra,
        &ini,
        scsi_dirty,
        hd_block,
        disk_write,
        vhd_cart.is_some(),
    );
    let mut vhd_on = boot_vhd_cart(t, &mut m, &ini, vhd_cart, &mut vhd_rom);
    boot_hd_late(
        t,
        &mut m,
        &mut link,
        &ini,
        &extra.path_h,
        &path_h2,
        vhd_img_pending,
        slave_boot,
        vhd_on,
        disk_write,
        &mut hd2_cur,
    );
    let mut fw_host_p: Option<*mut fwvol::FwUsbHost> = None;
    if mm_usb_on || vhd_on {
        let _ = usb_host_attach(
            t,
            &mut m,
            &mut usbio,
            &mut link.fwv,
            tsc_hz,
            &mut fw_host_p,
            true,
        );
    }
    img_io_sync(
        &mut m,
        link.hard.is_some(),
        usbio.as_mut().map(|s| -> &mut io_boot::Storage { s }),
        tsc_hz,
    );

    // 가상 하드 용량 부족 안내 창(창 22)이 알릴 칸(비트 0~5)·이미 창으로 알린 칸 (9.0.23 `vn_mask`·`vn_shown` — 같은 실행에서 같은 드라이브는 창을 한 번만, 이후는 한 줄 알림)
    let mut vn_mask = 0u8;
    let mut vn_shown = 0u8;
    // 안내 창은 마지막 실패 1 초 뒤에 (9.0.23 `vn_due`): (그때 본 칸, 열어도 되는 TSC)
    let mut vn_due = (0u8, 0u64);
    if vhd_on {
        let up = vhdboot::mount_all_with(&mut m, &ini, false, &mut |a| say(t, a), &mut |i, e| {
            if e == "full" {
                vn_mask |= 1 << i;
            }
        });
        note(
            t,
            format_args!(
                "X86MSX VHD: {up} virtual hard disk(s) mounted from {}\n",
                vhdboot::VMF_ROOT
            ),
        );
    }

    bootlog::diag_stage("kbd.start");
    let BootInput {
        mut own_kbd,
        mut usb,
        hid,
        ps2,
        n_usb,
        mkbd,
        b2c,
    } = boot_input(
        t,
        &mut m,
        usbio.as_ref(),
        &ini,
        &spec,
        key_layout,
        remap,
        mouse_port_cfg,
        early_connect,
        pre_ps2,
    );
    carry.ps2 = Some(ps2);
    // 진단: 키 행렬이 바뀐 처음 몇 번 (프레임, 행, 값, 그 행을 Z80 이 읽은 횟수)
    let mut klog = [(0u64, 0u8, 0u8, 0u32); 24];
    let mut klog_n = 0usize;
    let mut swapped: Option<(usize, usize)> = None;
    // 상태 저장(S2d): 지금 기종·매체(불러오기 전 같은지 본다), 상태 버퍼·서비스 조각 버퍼(처음 쓸 때 잡음)
    // 슬롯·테이프·칩·속도 칸은 저장·불러오기 직전에 `fill_media` 가 지금 기계에서 채운다 (대조 점검 28번 — 부팅 때 한 번만 채우면 실행 중 바꾼 카트리지가 빠짐)
    // 기종을 바꿨으면 꽂혀 있던 디스크·카세트를 새 기계에 (9.0.23 `msx_tape_insert`·`disks_reinsert`; 카세트는 처음 위치부터)
    let mut pick_name_b = pick_name_b;
    if m.dev.media.fdc_kind != 0 {
        for (d, c) in carry.disk.iter().enumerate() {
            let Some(buf) = c.copy(t, 0) else { continue };
            m.dev.media.fdc.insert(d, buf, c.wp);
            let (dst, len) = if d == 0 {
                (&mut pick_name, &mut len_a)
            } else {
                (&mut pick_name_b, &mut len_b)
            };
            dst[..c.len].copy_from_slice(&c.path[..c.len]);
            *len = c.len;
        }
        if disk_write && (len_a > 0 || len_b > 0) {
            let a = (len_a > 0).then(|| core::str::from_utf8(&pick_name[..len_a]).unwrap_or("?"));
            let b = (len_b > 0).then(|| core::str::from_utf8(&pick_name_b[..len_b]).unwrap_or("?"));
            link.disk_sync = Some(usbmenu::DiskSync::new(a, b));
        }
    }
    let mut tape_name = tape_name;
    if tape_port && let Some(buf) = carry.tape.copy(t, 1 << 20) {
        m.dev.io.tape.insert(Some(buf), carry.tape.size);
        tape_name.0[..carry.tape.len].copy_from_slice(&carry.tape.path[..carry.tape.len]);
        tape_name.1 = carry.tape.len;
    }
    let mut media = shell::stfile::Media::new();
    media.set_machine(name);
    if len_a > 0 {
        media.set_disk_a(core::str::from_utf8(&pick_name[..len_a]).unwrap_or(""));
    }
    if len_b > 0 {
        media.set_disk_b(core::str::from_utf8(&pick_name_b[..len_b]).unwrap_or(""));
    }
    // 9.0.23 `hd_path`: 어느 길(옛 캐시·새 저장장치·SCSI 메모리)로 꽂았든 꽂힌 하드 이미지의 경로 — 상태 머리와 기종별 기록(`env_save_current`)이 읽음
    if link.hard.is_some() || link.bhd.is_some() || scsi_hd.is_some() {
        media.set_hard(core::str::from_utf8(&extra.path_h[..extra_h_len]).unwrap_or(""));
    }
    let mut st_buf: Option<(&'static mut [u8], &'static mut [u8])> = None;
    let mut st_log: [(&str, u64, u16); 8] = [("", 0, 0); 8];
    let mut st_log_n = 0usize;

    // 위에서 따로 꽂은 X86MSX 묶음 카트리지(슬롯 A)의 종류를 적어 둔다 — 9.0.23 `cart_special[n]`, X86MSX 묶음 '한 종류는 한 슬롯에만' 규칙(`x86_cart_in_other_slot`)이 본다
    match m.dev.slots.carts[0].as_ref().map(|c| c.mapper) {
        Some(Mapper::Mmedia) => specials.set(0, Some(settings::MMEDIA_KIND)),
        Some(Mapper::Net) => {} // 위 네트워크 카트리지 길이 유선 59·무선 68 을 적음
        _ => {}
    }
    specials.note_vhd_carts(&m); // 가상 하드 카트리지는 뒤쪽 슬롯에 꽂혀 있을 수 있음
    // 위에서 `Specials` 에 적지 않고 꽂은 특수 카트리지의 종류 (상태 머리의 9.0.23 저장 번호용 — 그 칸을 빼거나 바꾸면 `sram_special` 이 거짓이 되어 안 씀)
    let mut boot_sp = [-1i16; msx::CART_SLOTS];
    if specials.kind(0).is_none()
        && cart.is_none()
        && let Some(c) = m.dev.slots.carts[0].as_ref()
    {
        boot_sp[0] = match c.mapper {
            Mapper::Hbi55 => settings::HBI55_KIND as i16,
            Mapper::Rs232 => settings::RS232_KIND as i16,
            Mapper::Gouda | Mapper::MegaScsi | Mapper::WaveScsi => scsi
                .filter(|&n| settings::is_scsi_special(n))
                .map_or(-1, i16::from),
            _ => -1,
        };
    }
    if specials.kind(1).is_none() && m.dev.slots.carts[1].is_some() && m.dev.video.v9.is_some() {
        boot_sp[1] = GFX9000_KIND; // 시작 때 `v9_cart_insert` 로 슬롯 B 에 꽂은 Gfx9000
    }
    let mut slot_exp = cur.slot_expand.unwrap_or(0); // 9.0.23 `slot_expand`(기종 기본값과 다른 비트) — 상태 머리에 적음

    boot_special_carts(
        t,
        tsc_hz,
        &mut m,
        &mut specials,
        (&ini, spec.prof.id),
        &mut usbio,
        &mut link.fwv,
    ); // 특수 카트리지 표의 일반 종류 꽂기
    // 위 일반 길로 켜진 V9990(Video9000)에도 화면 그림자를 (Gfx9000 시작 길은 [`boot_dev_video`] 가 줌)
    if m.dev.video.v9.is_some()
        && !scr.has_v9_shadow()
        && let Some(sh) = hal::uefi::alloc_pages(t, msx_core::v9990::FB_BYTES, false)
    {
        sh.fill(0);
        scr.set_v9_shadow(sh);
    }
    // IDE (Sunrise) 판 (9.0.23 `vhd_dos_mode`): Nextor 판 카트리지 없이 IDE (Sunrise) 가 꽂혔고 가상 하드 폴더가 있으면 첫 폴더를 IDE 마스터로 (하드 이미지를 쓰면 그쪽)
    if !vhd_on
        && link.hard.is_none()
        && link.bhd.is_none()
        && m.dev.media.ide_io[0].is_none()
        && (0..msx_core::vhd::VHD_N).any(|i| ini.vhd_dir(i).is_some())
        && vhdboot::sunrise_mode(&m, &specials)
    {
        if m.dev.media.vhd_vols.is_none()
            && let Some(v) = vhdboot::make_vols(t)
        {
            v.lfn = ini.vfat_lfn != Some(false);
            m.dev.media.vhd_vols = Some(v);
        }
        if m.dev.media.vhd_vols.is_some()
            && usb_host_attach(
                t,
                &mut m,
                &mut usbio,
                &mut link.fwv,
                tsc_hz,
                &mut fw_host_p,
                true,
            )
        {
            vhd_on = true;
            let up =
                vhdboot::mount_all_with(&mut m, &ini, true, &mut |a| say(t, a), &mut |i, e| {
                    if e == "full" {
                        vn_mask |= 1 << i;
                    }
                });
            note(
                t,
                format_args!(
                    "IDE (Sunrise): {up} virtual hard disk(s) as IDE disks from {}\n",
                    vhdboot::VMF_ROOT
                ),
            );
        }
    }
    // 카트리지가 없으면 가상 하드도 마운트가 아니다: 기록에 하드용 카트리지가 아예 없는데 폴더만 남은 것은 비운다
    // (기록에는 있는데 롬을 못 읽어 못 꽂은 것은 폴더를 그대로 둔다)
    if vhd_any(&ini) && !specials.hard_cart_in(&m) && !ini.wants_hard_cart() {
        for i in 0..msx_core::vhd::VHD_N {
            ini.set_vhd_dir(i, "");
            cur.set_vhd_dir(i, "");
        }
        note(t, format_args!("vhd: no cartridge for the virtual disk - folders unmounted
"));
    }
    // 소리 탭 스위치: 기종 상태 저장이 켜져 있으면 이 기종의 기록을 먼저 덮고 장치에 반영
    if cur.resume_flags() != (false, false) {
        cur.snd_env_apply(name);
    }
    snd_apply(
        t,
        tsc_hz,
        &mut m,
        &mut specials,
        vol_of(&mut usbio, &mut link.fwv),
        &mut mixer,
        &mut cur,
    );
    let mut midi_pruned = None; // 코어가 모자라 꽂지 않은 MIDI 음원 (앱을 만든 뒤 알림)
    let placed = boot_midi(
        t,
        &mut m,
        &midi_cfg,
        midi_synth,
        &mut midi_assets,
        sf_name_str(&sf_buf, sf_len),
        &mut midi_out,
        cur.sc55_set.unwrap_or(0),
        &mut midi_pruned,
        &mut midi_keep,
    ); // MIDI 기계 틀·소프트웨어 음원
    // 이번에 안 쓴 넘겨받은 음원은 다음 기종 바꾸기 때 다시 넘긴다
    midi_spare.gm = midi_spare.gm.take().or(midi_keep.gm);
    midi_spare.mt32 = midi_spare.mt32.take().or(midi_keep.mt32);
    midi_spare.sc55 = midi_spare.sc55.take().or(midi_keep.sc55);
    let BootSram {
        sram_ctl,
        sram_rom,
        sram_special,
    } = boot_sram(
        t,
        tsc_hz,
        &mut m,
        cart.map(|c| c.0),
        name,
        &mut usbio,
        &mut link.fwv,
    ); // SRAM·플래시 불러오기

    let (sd, audio) = boot_sound(
        t,
        tsc_hz,
        ini.audio_out.unwrap_or(0),
        &mut usbio,
        mixer,
        midi_out,
    ); // 소리 열기 (HDA → USB audio → virtio-snd)
    drvboot::sound_result(sd.info.as_str()); // 소리 블록 결과를 PC 기억에 (블록이 코덱을 켰나)

    {
        // PCI 랜카드 통계(시험판 진단): 링크·첫 송신·첫 수신(bit0 링크, bit1 송신, bit2 수신)이 여기까지 왔는지
        let p = io_boot::pci_nic_snapshot();
        bootlog::diag_note(format_args!(
            "pcinic: link={}M full={} first={:X} tx={} rx={} bad={} full_q={} resets={} why={} isr={:X}",
            p.link_mbps,
            p.link_full,
            p.first,
            p.tx_ok,
            p.rx_ok,
            p.rx_bad,
            p.tx_full,
            p.resets,
            p.last_reset_why,
            p.last_isr
        ));
    }
    bootlog::diag_stage_risky("frame.first");
    usbmenu::bootlog_save(usbio.as_mut(), tsc_hz); // 소리·PCI 랜 줄까지 (시험판 전용)
    // ---- 프레임 고리 (9.0.23 main.c 3393~: TSC 마감, 4프레임 넘게 밀리면 다시 맞춤)
    let t_start = hal::time::tsc();
    let ms = |tsc: u64| ((tsc - t_start) * 1000 / tsc_hz) as u32;
    // 진단 글 (S2e-1): 9.0.23 DIAG.TXT 꼴 — F10 "시스템 보기"·LOG\DIAG.TXT. 부른 때의 값으로 만든다.
    let mut diag_buf = [0u8; 16384];
    let mut about_mem: Option<(&'static mut [u8], &'static mut [shell::helpview::WLine])> = None; // About 창 본문·줄 자리 (처음 열 때 한 번 잡음)
    // 화면 위 메뉴에 머문 시간(기계가 멈춤) — 속도·바쁨·프레임 틈에서 뺀다
    let mut hd_ask: Option<(usize, u64, u8, [u8; io_svc::PATH_MAX])> = None; // 하드 이미지를 이을 카트리지를 고르는 창(15)을 열 일: (경로 길이, 크기, 이미지 안 NEXTOR.SYS 버전, 경로)
    let mut reboot_after = false; // "PC 재부팅" 확인에서 예 — 끝낼 때와 같은 정리를 한 뒤 PC 를 다시 시작 (9.0.23 `A_REBOOT_NOW`)
    let mut switch_to: Option<&'static str> = None; // 기종 고르기 창에서 고른 기종 — 끝낼 때와 같은 정리를 한 뒤 그 기종으로 다시 켬
    let mut same_restart = false; // 위 다시 켜기가 '같은 기종 다시 시작'(VDP 종류 바꿈)이면 참 — 기종이 바뀐 것이 아니므로 하드 이미지를 이어 감
    let mut mach_store: Option<&'static mut [shell::machwin::Entry]> = None; // 기종 고르기 창의 목록 자리 (처음 열 때 한 번 잡음)
    let mut font_cache = usbart::FontCache::default(); // 언어 창에서 고른 글꼴 (한 번 읽은 것은 다시 안 읽음)
    // ---- 메뉴 막대·실행 단축키 (UI-1): 속도·CTRL 리셋·알림·PC 포인터·녹음 녹화
    // CTRL 을 누른 채 리셋한 뒤 CTRL 을 눌러 두는 남은 프레임 (9.0.23 `ctrl_hold`, 켤 때·리셋 때는 `BootCtrl` 이면 [`CTRL_HOLD`])
    /// 9.0.23 `CTRL_HOLD`: MSX2+ 는 디스크 롬이 600 프레임쯤에야 키를 본다
    const CTRL_HOLD: u32 = 700;
    // `BootCtrl` 은 속성 창에서 바꾸면 곧바로 다음 켜기부터 (9.0.23 은 전역 `boot_ctrl` 을 켤 때마다 봄)
    let boot_ctrl_of = |on: Option<bool>| if on == Some(true) { CTRL_HOLD } else { 0 };
    let mut ctrl_hold = boot_ctrl_of(ini.boot_ctrl);
    // 하드 디스크 창의 Shift+F5: 다시 시작한 뒤 Del 을 눌러 두는 남은 프레임 (하드보다 디스켓으로 먼저 부팅)
    let mut del_hold = 0u32;
    let mut rt_bufs: Option<(&'static mut [u8], &'static mut [u8])> = None; // 실행 중 특수 카트리지의 롬 읽기 자리
    let mut rt_dbs: Option<cartio::LoadedDbs> = None; // 실행 중 카트리지 넣기용 롬 DB (처음 쓸 때 읽음)
    // 앱: 기계와 지금까지 만든 묶음을 한 구조체로 (이 아래에서는 `app.m`·`app.pace` 등으로 씀)
    let mut app = App::new(AppNew {
        tsc_hz,
        t_start,
        m,
        audio,
        link,
        hid,
        prn,
        sd,
        cur,
        net_icon: net_icon_h,
        sram_ctl,
        ini,
        vsync,
        scr,
        mn,
        gop,
        back,
        direct,
        icons,
        pick_name,
        pick_name_b,
        specials,
        tape_name,
        boot_sp,
        sram_rom,
        sram_special,
        midi_synth,
        midi_assets,
        placed,
        sf_buf,
        sf_len,
        midi_spare,
    });
    app.menu.wired_card = net_drv.wired;
    // 켤 때는 일꾼 수를 어림(코어 − 2)으로 봐서 무거운 롬 음원을 뺐는데 실제로는 일꾼이 떠 있다 (2코어 PC 의 펌웨어 USB 길):
    // 지금 읽기를 건다 (2026-12-28: 전에는 설정을 한 번 건드릴 때까지 FM 으로 났음)
    if midi_cut[0] != 0 && POOL.workers_started() > 0 {
        let keep = app.cur.midi; // 코어 때문에 뺀 음원도 설정에는 남김 (2026-12-28)
        app.midi_refresh(t);
        app.cur.midi = keep;
    }
    // 입력 장치 창의 그림은 MSX 가 돌기 전인 지금 풀어 둔다 (창을 열 때 풀면 그 프레임에 소리가 끊김)
    app.in_key = (app.disp.mn.w, app.disp.mn.h);
    let art_t0 = hal::time::tsc();
    (app.in_art, app.in_store) = input_art_boot(t, app.in_key);
    app.midi_cm_fit(); // 지난 기종에서 넘어온 CM-32P 는 CM-64 로 고른 기계가 있을 때만 붙여 둠
    // 전면창 고르기 상자에 쓸 "롬이 있는 음원" 도 지금 살펴 둔다 (MSX 가 도는 중에 USB 를 기다리지 않게)
    let pick_t0 = hal::time::tsc();
    let mut pick_scr: Option<&'static mut [u8]> = None;
    app.front_pick_scan(t, tsc_hz, &mut usbio, &mut pick_scr, true);
    bootlog::diag_note(format_args!(
        "MIDI module picker: ROM check {} in {} ms before the MSX starts",
        if app.midi.pick_dim.is_some() { "done" } else { "found nothing" },
        hal::time::tsc().wrapping_sub(pick_t0) / (tsc_hz / 1000).max(1)
    ));
    bootlog::diag_note(format_args!(
        "input window pictures: joystick {} mouse {}, made in {} ms before the MSX starts",
        app.in_art.joy.is_some(),
        app.in_art.mouse.is_some(),
        hal::time::tsc().wrapping_sub(art_t0) / (tsc_hz / 1000).max(1)
    ));
    // 준비 끝: 방이 환해지고(켠 뒤 적어도 1.5초) 모니터 속으로 들어간다 — 돌아오면 검은 화면
    bootlog::diag_stage("title.finish"); // 멈춤 감시가 이 구간을 멈춤으로 보지 않는다 (`bootlog::tick`)
    if let Some((ready, end)) = titleboot::finish(t) {
        bootlog::diag_note(format_args!(
            "title: the boot was ready {ready} ms after the title came up, the MSX starts at {end} ms"
        ));
        let mut g = [(0u32, 0u32); 8];
        let n = titleboot::gaps(&mut g);
        bootlog::diag_note(format_args!(
            "title: the timer was held up {n} times for over 150 ms (start ms, length ms; first 8): {g:?}"
        ));
    }
    bootlog::hold_warnings(t, 6); // 경고가 있었으면 큰 글씨로 몇 초 (MSX 화면이 덮어 쓰기 전에)
    app.pace.target = hal::time::tsc(); // 타이틀이 보인 시간은 밀린 것이 아님
    if MACHINE_FELL_BACK.swap(false, core::sync::atomic::Ordering::Relaxed) {
        app.disp.toast.f(S::MachineFallback, format_args!("{FALLBACK_MACHINE}"));
    }
    // 알림은 프로그램이 도는 동안 한 번만 (기종을 바꿔 `main_loop` 가 다시 들어와도 되풀이하지 않음)
    static NET_DUP_SHOWN: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
    if net_plan.dropped && !NET_DUP_SHOWN.swap(true, core::sync::atomic::Ordering::Relaxed) {
        app.disp.toast.f(S::NwNetDup, format_args!("")); // 옛 설정에 네트워크 카트리지가 둘 이상이라 첫 슬롯만 꽂았음 (부팅 로그에도 한 줄)
    }
    if let Some((b, kind)) = midi_pruned {
        let name = if kind == msx_core::mididev::MDK_GS {
            shell::propwin::GS_MODELS.iter().find(|m| Some(m.1) == app.cur.sc55_set).map_or("SC-55", |m| m.0)
        } else {
            msx_core::mididev::class(kind).name
        };
        app.disp.toast.f(b.text(), format_args!("{name}")); // 코어가 모자라 꽂지 않은 MIDI 음원 (2026-12-12)
    }
    app.wifi_bg = net_side.as_ref().and_then(|p| p.wifi_side());
    usbled::setup(t, &app.disp.mn, &app.disp.back[..], tsc_hz); // USB 표시등 (화면 오른쪽 아래 끝)
    // LogDiag: 켠 뒤 10 초, 그 뒤 1 분마다 (9.0.23 과 같음)
    // `App::diag_text` 에 넘길 지역 값 묶음 (부를 때마다 만듦)
    // ---- 라이브 창 (§8-25): 화면 위 창이 떠 있어도 기계·소리는 계속 돈다. 창 안의 대기 루프가 `live_wait` 로 프레임을 돌려 준다.
    // `App::emu_frame`·`App::live_tick` 에 넘길 지역 변수 묶음 (부를 때마다 만듦 — `special_a` 는 그때의 카트리지 종류 플래그로)
    macro_rules! frame_env {
        () => {
            FrameEnv {
                t,
                tsc_hz,
                t_start,
                par: &par,
                name,
                turbo_r: spec.prof.s1990,
                len: (len_a, len_b),
                special_a: music
                    || makoto
                    || dual_psg
                    || hbi55
                    || rs232
                    || (net_cart && net_plan.slot == Some(0))
                    || mmedia_cart
                    || (vhd_cart.is_some() && ini.vhd_cart_slot() == 0)
                    || scsi.is_some(),
                gfx9000,
            }
        };
    }
    // 카트리지를 빼거나 바꾸기 전에 그 슬롯의 바뀐 SRAM·플래시를 USB 에 (9.0.23 `cart_remove` 의 `sram_save(n)` — 2 초 기다림 없이)
    macro_rules! sram_save_slot {
        ($n:expr) => {{
            let sn: usize = $n;
            app.sram_save_slot(tsc_hz, name, &mut usbio, sn);
        }};
    }
    // 상태 머리를 지금 기계로 채운다 (저장·불러오기 직전 — `fill_media`)
    macro_rules! media_now {
        () => {
            fill_media(
                &mut media,
                &app.m,
                &app.cs.specials.present_kinds(&app.m),
                &app.cs.boot_sp,
                &app.cs.sram_rom,
                &app.cs.sram_special,
                core::str::from_utf8(&app.cs.tape_name.0[..app.cs.tape_name.1]).unwrap_or(""),
                scsi,
                slot_exp,
                (app.pace.speed_pct, app.pace.speed_max),
            )
        };
    }
    // 불러온 머리의 속도를 되살린다 (9.0.23 state_load_from 끝 — 대조 점검 35번)
    macro_rules! speed_from {
        ($head:expr) => {
            if let Some(h) = $head.as_ref()
                && restore_speed(h, &mut app.pace.speed_pct, &mut app.pace.speed_max)
            {
                app.pace.target = hal::time::tsc();
                app.perf.resume(app.pace.target);
            }
        };
    }
    // 9.0.23 `vhd_any`: 가상 하드 폴더(VhdDir1~6)가 하나라도 연결됨 (하드 이미지와 가상 하드 폴더는 둘 중 하나만)
    macro_rules! vhd_any {
        () => {
            vhd_any(&ini)
        };
    }
    // 9.0.23 hd_eject_unit(0): IDE 마스터 하드 이미지를 비운다 (밀린 쓰기는 부르는 쪽이 먼저 `finish_all`). 뺐으면 `true`
    macro_rules! hd_eject0 {
        () => {{
            let had = app.link.hard.is_some() || app.link.bhd.is_some();
            if had {
                if let Some(b) = app.link.bhd.as_mut() {
                    let _ = b.flush(tsc_hz);
                    if let Some(st) = usbio.as_mut() {
                        let _ = st.close_block_image();
                    }
                }
                app.link.hard = None; // 슬레이브의 캐시도 함께 사라짐 (9.0.23 `hd_eject_unit(0)`: 마스터를 빼면 슬레이브도 뺌)
                app.link.bhd = None;
                app.m.dev.media.ide.dev[0].attach(0);
                app.m.dev.media.ide.dev[1].attach(0);
                app.m.dev.media.ide_io[0] = None;
                media.set_hard("");
                hd2_cur.clear();
            }
            if app.m.dev.media.vhd.img.on {
                // 9.0.23 hd_eject_unit(0): 하드 이미지용으로 이어 둔 가상 하드 카트리지(`vhd_img`)면 이미지를 떼고, 폴더가 없으면 그 카트리지도 뺌
                app.m.dev.media.vhd.img.detach();
                if !vhd_any!() {
                    for k in 0..msx::CART_SLOTS {
                        if app.m.dev.slots.carts[k].as_ref().is_some_and(|c| c.mapper == Mapper::Vhd) {
                            app.cs.specials.eject(&mut app.m, k);
                            app.cs.sram_special[k] = false;
                            app.cs.sram_rom[k].1 = 0;
                        }
                    }
                }
            }
            had
        }};
    }
    // 9.0.23 hd_eject_unit(1): IDE 슬레이브 하드 이미지만 뗀다 (밀린 쓰기는 부르는 쪽이 먼저 `finish_all`). 뗐으면 `true`
    macro_rules! hd_eject1 {
        () => {
            app.hd_eject1(&mut hd2_cur)
        };
    }
    // 하드 이미지를 실행 중에 이을 카트리지가 있는가 (9.0.23 `hd_cart_ok`: IDE 카트리지 또는 가상 하드 카트리지)
    macro_rules! hd_cart_ok {
        () => {
            app.m.dev.has_ide() || app.m.dev.vhd_on()
        };
    }
    // 9.0.23 `hd_auto_cart`·`hd_cart_chosen` 가 `special_apply(n, kind, 1)` 로 하드용 카트리지를 슬롯 `$sn` 에 꽂는 일: 롬을 `Machines\` 에서 읽고(가상 하드는 드라이버 뱅크를 붙여 만들고)
    // `extdev::insert` 로 꽂는다. 꽂았으면 `true` (같은 카트리지가 이미 있으면 `Same` 이라 `false` — 9.0.23 도 quiet 로 돌려줌)
    macro_rules! hd_cart_put {
        ($sn:expr, $sp:expr, $vol:expr) => {{
            App::hd_cart_put(
                &mut app.m,
                &mut app.cs,
                t,
                tsc_hz,
                &mut rt_bufs,
                &ini,
                &mut vhd_on,
                $sn,
                $sp,
                $vol,
            )
        }};
    }
    // 설정 쓰기·MIDI 롬 읽기가 같이 쓰는 한 덩이 작업 칸 (처음 쓸 때 잡음)
    let mut set_scratch: Option<&'static mut [u8]> = None;
    // 창 안 대기 메서드(`App::live_wait`·`ask_window`·동작 처리 덩이)에 넘길 지역 값 묶음 (부를 때마다 빌려 만듦)
    macro_rules! live_loc {
        () => {
            LiveLoc {
                usbio: &mut usbio,
                set_scratch: &mut set_scratch,
                env: frame_env!(),
            }
        };
    }
    // 가상 하드·하드 이미지 잇기·끊기 메서드(`App::hd_connect`·`hd2_connect`·`vhd_*`)에 넘길 지역 값 묶음 (부를 때마다 빌려 만듦)
    macro_rules! vhd_loc {
        () => {
            VhdLoc {
                ini: &mut ini,
                usbio: &mut usbio,
                hd2_cur: &mut hd2_cur,
                media: &mut media,
                rt_bufs: &mut rt_bufs,
                vhd_on: &mut vhd_on,
                fw_host_p: &mut fw_host_p,
                vn_mask: &mut vn_mask,
                vn_shown,
                scsi_hd: scsi_hd.is_some(),
                disk_write,
                name,
            }
        };
    }
    // 확인·고르기 창 (9.0.23 창 15, `shell::askwin`): MSX 화면을 다시 올리고 창을 띄워 키를 기다린다. 끝나면 화면·키를 되돌려 놓고 답을 돌려준다
    // `$kind` = 끝내기·PC 다시 시작 확인·하드용 카트리지 고르기, `$hd_ver` = 이미지 안 NEXTOR.SYS 버전(고르기 창의 처음 포인트)
    macro_rules! ask_window {
        ($kind:expr, $hd_ver:expr) => {{
            app.ask_window(
                &mut LiveLoc {
                    usbio: &mut usbio,
                    set_scratch: &mut set_scratch,
                    env: frame_env!(),
                },
                $kind,
                $hd_ver,
            )
        }};
    }
    // 가상 하드 용량 부족 안내 창 (9.0.23 창 22, `shell::vhdform::Notice`): `ask_window!` 와 같은 길 — 화면을 올리고 키를 기다려 고른 것(`NoticeEv`)을 돌려준다
    macro_rules! vhd_notice_window {
        ($notice:expr) => {{
            app.vhd_notice_window(
                &mut LiveLoc {
                    usbio: &mut usbio,
                    set_scratch: &mut set_scratch,
                    env: frame_env!(),
                },
                $notice,
            )
        }};
    }
    // 설정 자동 저장 시각 (아래 고리의 `sync_cur` 설명): 반 초마다 바뀌었나 보고, 바뀐 뒤 2 초·소리 없이 1 초면 쓴다
    let (mut set_due, mut set_check_at, mut set_loud_at) = (0u64, 0u64, 0u64);
    // 설정 쓰기가 실패한 뒤의 다시 쓰기: 실패했으면 같은 내용을 간격을 두고 다시(2 초 → 4 → 8 → 최대 10 초), 메인 고리는 기다리지 않음 (2026-12-21)
    let (mut set_fail, mut set_gap) = (false, 0u64);
    // 영구 실패의 알림 띠를 이미 올렸는가 / 설정 창 저장 뒤 "저장했습니다" 알림을 기다리는가
    let (mut set_band, mut set_toast) = (false, shell::wnote::SaveToast::default());
    // 유선·무선의 임대 기한을 마지막으로 살핀 때와 그 주소
    let mut lease_seen = [(0u64, [0u8; 4]); 2];
    // ---- 설정 자동 저장 (3차 A, 9.0.23 `settings_changed`·`settings_flush`): 지금 상태를 `cur` 에 모아 글로 만들고, 마지막으로 쓴 글과 다르면
    // 2 초 뒤(그동안 또 바뀌면 그대로 기다림) 소리가 1 초 넘게 없을 때 루트의 x86msx.ini 에 쓴다(9.0.23 5.3.56: 연주 중에는 미룸). 끝낼 때도 한 번.
    // 쓰기 실패는 화면 띠로 알리고(규칙: 쓰기 실패는 오류), 9.0.23 처럼 같은 내용을 되풀이해 쓰지는 않는다(다음에 바뀌면 다시)
    let ini_hash = |b: &[u8]| {
        b.iter().fold(0xCBF2_9CE4_8422_2325u64, |h, &c| {
            (h ^ u64::from(c)).wrapping_mul(0x0000_0100_0000_01B3)
        })
    };
    // 기종별 기록 (9.0.23 `env_save_current`·`cmos_capture`): 지금 기종의 슬롯 확장·마우스 포트·반전·잠금·특수 카트리지·하드 이미지·가상 하드·배터리 백업을 기록해 둔다 —
    // `usbmenu::settings_text` 가 그 기록을 설정 파일(`Env<n>`·`EnvV<n>`·`Cmos<n>`)에 덧붙이고, 기록이 바뀌면 글이 달라져 자동 저장이 된다. `cur` 를 모은 뒤(`sync_cur`)에 부른다
    // `App::save_cur` 에 넘길 `App` 밖 지역 값 (부를 때마다 빌려 만듦)
    macro_rules! save_env {
        () => {
            SaveEnv {
                t,
                tsc_hz,
                video: &video,
                hds: (media.hard(), hd2_cur.as_str()),
                name,
                cmos_battery: spec.prof.cmos_battery != 0,
                pers: &mut pers,
                set_scratch: &mut set_scratch,
                sc_file_last: &mut sc_file_last,
            }
        };
    }
    sync_cur(
        &mut app.cur,
        &app.audio.mixer,
        &app.hid.inp,
        &video,
        &app.disp.icons,
        app.reset.flags(),
        &app.m.dev.video.vdp,
    );
    app.sync_env(
        (media.hard(), hd2_cur.as_str()),
        &mut pers,
        name,
        spec.prof.cmos_battery != 0,
    );
    // 처음 기준 = 읽은 설정 그대로의 글 (아무것도 안 바꾸면 쓰지 않음)
    // 켤 때 단축키 손질로 바뀌었으면(`sc_moved`) 마지막으로 쓴 글이 없는 것으로 두어 곧 저장되게 (9.0.23 `sc_force_vol` 등의 `settings_changed`)
    let mut set_own = false; // 자동 저장이 스스로 건 쓰기 (창의 저장과 가름)
    let mut set_saved = if sc_moved {
        0
    } else {
        pers.settings_text(&app.cur, ini_hash).unwrap_or(0)
    };
    // 기본 폴더(9.0.23 `vhd_make_dirs`)는 MSX 를 먼저 돌리고 뒤에서 만든다 (`shell::defdirs`)
    let mut def_dirs = shell::defdirs::DefDirs::default();
    // 지난번에 본 켜기 횟수: 카트리지·하드 삽입 뒤 다시 시작처럼 어느 길로 켜졌든 `BootCtrl` 을 다시 건다 (9.0.23 `power_on` → `fw_boot_ctrl`)
    let mut power_seen = app.m.dev.power_ons;
    let mut del_seen = (false, (false, false, false, 0usize), app.m.dev.power_ons);
    let mut auto_ctrl = shell::autoctrl::AutoCtrl::default();
    // 가상 하드를 받는 카트리지가 있었는가 (빠지면 마운트도 푼다)
    let mut hard_cart_was = app.cs.specials.hard_cart_in(&app.m);
    // 소리 탭: 슬롯의 특수 카트리지가 바뀌면 그 장치의 스위치는 "따름"으로, 꺼 둔 음원 알림은 켜기마다 한 번
    let mut cart_seen: [Option<i32>; msx::CART_SLOTS] =
        core::array::from_fn(|n| app.cs.specials.kind(n));
    let mut off_noticed = 0u32;
    app.vdp_boot = app.cur.vdp_kind.unwrap_or(0).min(2); // 이번 부팅이 쓴 VDP 종류
    app.m.dev.video.vdp.force_hs = app.cur.v9968_fast != Some(false); // V9968 고속 스위치 (기본 켬)
    loop {
        // 방식에 따라 이 바퀴를 어떻게 돌지: 끝내는 중이면 나가고, 앞 바퀴의 메뉴·창 표시가 `continue` 로 남았으면 기계 방식으로 되돌림
        if app.misc.mode == Mode::Quit {
            break;
        }
        app.misc.mode = app.misc.mode.leave_ui();
        let mut f0 = hal::time::tsc();
        app.prof.ui_end(); // 앞 바퀴의 창/메뉴 구간이 `continue` 로 끝났으면 여기서 닫음
        hal::hda::hda_heartbeat(); // 소리 멈춤 감시: 메인 고리가 살아 있다는 표시 (펌웨어 타이머가 ≈167 ms 넘게 못 보면 링을 0 으로)
        bootlog::run_beat(1); // 시험판 멈춤 감시: 구간 번호
        if bootlog::take_band_clear() {
            app.disp.scr.invalidate(); // 멈춤 띠가 남아 있음 → 다음 그리기에서 여백까지 전부 다시
        }
        app.midi_pump(t, tsc_hz, &mut usbio, &mut set_scratch); // MIDI 롬·SoundFont 읽기·롬 부팅을 프레임마다 조금씩 (읽는 중이 아니면 아무 일 없음)
        bootlog::run_beat(11); // 11 = 롬 조금씩 읽기 (run.1 을 잘게: 2026-12-18 USB 뺄 때 run.1 에서 4 초)
        app.rom_pump(t, tsc_hz, &mut usbio, name); // 소리 탭에서 켠 MoonSound·Makoto 롬도 조금씩
        bootlog::run_beat(12); // 12 = 시계·망
        // PC 시계 (1 초마다): 새로 쓰는 파일에 찍을 날짜·시각(상태 목록의 날짜), 그리고 RTC 가 있는 기종이면 PC 시계 → MSX RTC (9.0.23 `rtc_sync`):
        // 처음 한 번은 무조건, 그 뒤 1 초 넘게 어긋났을 때만(멈춤·속도 조절 뒤). (MSX 가 고친 시계를 PC 에 되돌려 쓰는 `rtc_push_pc` 는 PC 설정을 바꾸는 일이라 안 함)
        if rtc_last == 0 || f0 - rtc_last >= tsc_hz {
            if let Some(tm) = hal::uefi::get_time(t) {
                let [year, month, day, hour, min, sec] = tm;
                fs::fat_create::set_clock(fs::fat_create::FatTime {
                    year: year as u16,
                    month: month as u8,
                    day: day as u8,
                    hour: hour as u8,
                    min: min as u8,
                    sec: sec as u8,
                });
                if app.m.dev.io.rtc.on {
                    let pc = msx_core::rtc::secs(tm[0], tm[1], tm[2], tm[3], tm[4], tm[5]);
                    if rtc_last == 0 {
                        note(
                            t,
                            format_args!(
                                "RTC: set from the PC clock {:04}-{:02}-{:02} {:02}:{:02}:{:02}\n",
                                tm[0], tm[1], tm[2], tm[3], tm[4], tm[5]
                            ),
                        );
                    }
                    app.m
                        .dev
                        .io
                        .rtc
                        .sync_pc(pc, app.m.cpu.cycles, rtc_last == 0);
                }
            } else if rtc_last == 0 {
                say(
                    t,
                    format_args!("RTC: PC clock not readable - MSX RTC keeps its own time\n"),
                );
            }
            rtc_last = f0.max(1);
        }
        // 네트워크 카트리지 켜짐 규칙 (마스터님 결정 2026-11-28 2-4): 꽂고 빼고 상태를 불러온 뒤에도 그 드라이버가 동작하는 카트리지 하나만 켜 둔다 (이미 맞으면 아무 일 없음)
        {
            // 합친 카트리지는 한 슬롯뿐 (2026-12-20): 옛 상태 파일 등으로 둘 이상이 들어오면 뒤의 것을 빼고 알림
            if app.cs.specials.net_dedupe(&mut app.m) > 0 {
                app.disp.toast.f(S::NwNetDup, format_args!(""));
            }
            let kinds = app.cs.specials.present_kinds(&app.m);
            shell::cartctl::net_resolve(
                &mut app.m,
                &kinds,
                net_drv,
                app.cur.net_wired_on == Some(true),
                app.cur.net_wifi_on == Some(true),
            );
        }
        // 스위치를 IO 코어에 (꺼진 쪽은 아무 동작도 안 함, 인터넷은 켜진 쪽 가운데 유선 먼저)
        io_boot::NetProxy::set_switches(
            app.cur.net_wired_on == Some(true),
            app.cur.net_wifi_on == Some(true),
        );
        // 받은 주소와 기한을 적어 둔다 — 다음 시작에 그 주소부터 요청 (윈도우처럼)
        for (wifi, slot) in [
            (false, &mut app.cur.net_lease),
            (true, &mut app.cur.net_w_lease),
        ] {
            if let Some(got) = io_boot::NetProxy::lease(wifi)
                && keep_lease(t, slot, got, f0 / tsc_hz.max(1), &mut lease_seen[usize::from(wifi)])
            {
                set_check_at = 0;
            }
        }
        // 무선: 저장한 공유기가 있으면 칩이 켜진 뒤 자동으로 접속한다 (켜는 것·접속은 IO 코어가 기다리지 않고 진행)
        let pz = app.prof.now();
        // 네트워크 구간 조각별 시간 (2026-12-18 2번 PC: `hitch net 26·29 ms` — 무선 칩 쪽은 빠름)
        let mut nt = [hal::time::tsc(); 5];
        if let Some(mut side) = net_side.as_ref().and_then(|p| p.wifi_side()) {
            let p = &mut side;
            if app.cur.net_wifi_on == Some(true) {
                app.wifi_auto_tick(ms(f0));
            } else {
                // 꺼져 있는데 붙어 있으면(끈 직후·설정 화면에서 접속) 끊는다
                if rom_setup.as_ref().is_none_or(|s| s.is_boot())
                    && f0 >= wifi_cut_at
                    && p.wifi_peek()
                        .is_some_and(|(_, step, ..)| !matches!(step, 0 | 5 | 6))
                {
                    wifi_cut_at = f0 + tsc_hz;
                    p.wifi_disconnect();
                }
            }
            // 연결 상태가 바뀌면 한 번 알림 (상태를 쓰는 중에는 IO 코어가 답하지 못하므로 미룸)
            if app.cur.net_wifi_on == Some(true)
                && !shell::doneroute::bg_busy()
                && let Some(note) = wifi_notice.step(p, ms(f0))
            {
                app.disp.toast.f(note, format_args!(""));
            }
        }
        nt[1] = hal::time::tsc();
        // 시험판: 무선 켜기·스캔·접속 단계 기록(IO 코어가 쌓은 줄)을 껍데기 기록으로
        // 무선랜 블록 결과(된·안 된 파일)를 PCMEM.INI 에 — 기다리지 않음(IO 코어 파일 서비스), 결과가 새로 났을 때만.
        // (예전에는 창이 떠 있는 프레임(`live_tick`)에서만 불러, MSX 만 도는 동안은 `good` 이 적히지 않았다 — QEMU 시험 블록으로 찾음 2026-12-18)
        if let Some(st) = usbio.as_mut() {
            drvboot::tick(st);
        }
        nt[2] = hal::time::tsc();
        // 인터넷 시간 (9.0.23 `net_tick` → `ntp_step`·`ntp_apply`): 주소를 받으면 한 번 SNTP 로 PC 시계와 MSX RTC 를 맞춘다. PC 시계를 못 바꾸면 MSX 시계도 그대로
        // 상태를 쓰는 중에는 IO 코어가 네트워크 부름에 답하지 못해 주 코어가 기다리게 되므로 인터넷 시간은 뒤로 미룬다
        if !shell::doneroute::bg_busy()
            && let Some(p) = net_side.as_mut()
        {
            let online = msx_core::netcard::NetHost::net_state(p) == msx_core::netcard::NET_UP;
            if let Some(utc) = ntp.step(
                Some(p as &mut dyn msx_core::netcard::NetHost),
                online,
                ms(f0),
            ) {
                let (loc, tm) = ntp.local_time(utc);
                let ok = hal::uefi::set_time(t, tm);
                if ok {
                    app.m
                        .dev
                        .io
                        .rtc
                        .set(net::ntp::rtc_secs(loc), app.m.cpu.cycles);
                    app.m.dev.io.rtc.delta = 0;
                }
                ntp.applied(tm, ok);
            }
            if ntp.state != 0 && !ntp.text().is_empty() && ntp_said != ntp.state {
                ntp_said = ntp.state;
                bootlog::diag_note(format_args!("ntp: {}", ntp.text()));
            }
        }
        nt[3] = hal::time::tsc();
        if app.net_rom_setup(
            &mut rom_setup,
            &mut net_side,
            &mut ntp,
            net_drv,
            &mut set_check_at,
            &mut pending_act,
            ms(f0),
        ) {
            ntp.store(&mut app.cur);
            app.net_settings_save(tsc_hz, &mut usbio, &mut pers, &mut set_check_at, &mut set_toast);
        }
        nt[4] = hal::time::tsc();
        let us = |a: u64, b: u64| b.wrapping_sub(a) * 1_000_000 / tsc_hz.max(1);
        if us(nt[0], nt[4]) >= 8_000 {
            let rs = rom_setup.as_ref().map_or(0, |s| u8::from(s.is_boot()) + 1);
            bootlog::diag_note(format_args!(
                "net slow: total {} us = wifi auto/notice {} + wifi log {} + ntp {} + rom setup {} (rom_setup {})",
                us(nt[0], nt[4]),
                us(nt[0], nt[1]),
                us(nt[1], nt[2]),
                us(nt[2], nt[3]),
                us(nt[3], nt[4]),
                rs
            ));
        }
        app.prof.since(Zone::Net, pz);
        bootlog::run_beat(13); // 13 = 키·USB 장치 받기
        // 키: 받은 바이트·보고 → 앞단 → 입력 계층 → MSX 키 행렬 (9.0.23: kbc_poll·input_poll → fe_frame 의 process_keys → msx_run_frame)
        // USB 메모리를 빼거나 다시 꽂으면 알림 (MSX 는 계속 돎)
        if let Some(st) = usbio.as_ref() {
            let present = st.stick_present();
            if present == stick_out {
                stick_out = !present;
                app.disp.toast.f(
                    if present { S::UsbBack } else { S::UsbPulled },
                    format_args!(""),
                );
            }
        }
        bootlog::alive_msx(app.m.cpu.cycles.get(), app.misc.mode.paused());
        hal::uefi::ps2::poll(t, |b| {
            bootlog::alive_ps2();
            // 시험판: PrtSc 가 PC 에서 실제로 들어오는지 (화면 저장이 안 된다는 보고를 가리려고)
            app.hid.kb.push(b)
        });
        hal::uefi::usbkbd::poll(t, |i, r| usb[i].report(r, &mut app.hid.kb));
        if let Some(st) = usbio.as_mut() {
            while let Some(r) = st.poll_key_report() {
                own_kbd.report(&r, &mut app.hid.kb);
            }
            // 넘겨받은 컨트롤러의 USB 마우스·패드 (펌웨어 길 마우스·패드·PS/2·터치패드는 아래 `inp.poll` 이 함께 받는다)
            while let Some(e) = st.poll_mouse() {
                app.hid.inp.feed_own_mouse(
                    i32::from(e.dx),
                    i32::from(e.dy),
                    i32::from(e.wheel),
                    e.buttons,
                );
            }
            app.hid.inp.set_own_pads(st.pad_mask());
            app.hid.inp.set_own_mouse(st.mouse_now());
            while let Some((kind, ps)) = st.poll_pad() {
                if matches!(
                    kind,
                    usb_host::padmap::Kind::Joystick | usb_host::padmap::Kind::Gamepad
                ) {
                    app.hid.inp.feed_own_pad(ps.idx, ps.joy);
                }
            }
        }
        bootlog::run_beat(14); // 14 = 마우스·터치패드 읽기
        app.hid.inp.poll(t, ms(f0));
        bootlog::run_beat(15); // 15 = 입력을 MSX 로
        let kx = shell::mousein::MsxMouse::kx(
            app.disp.scr.out_w,
            app.disp.scr.out_h,
            if app.m.dev.video.vdp.hres512() {
                512
            } else {
                256
            },
            shell::screen::FRAME_LINES,
        );
        let (jo, mv) = app.hid.inp.frame(app.hid.kb.key_down(), false, kx);
        // PC 포인터: 메뉴·창이 없을 때는 보이지 않게 따라 움직임 (F10 으로 메뉴를 열면 그 자리에서 시작).
        // MSX 마우스를 안 쓸 때 MSX 화면에서 오른쪽 단추 = 메뉴 (9.0.23 `mouse_frame`)
        let rclick_menu;
        let mut corner_menu = false;
        {
            // 창을 닫은 뒤: 화면에 남은 포인터를 지움 (MSX 화면에는 포인터를 그리지 않는다 — MSX 마우스를 켜면 MSX 프로그램의 마우스)
            if let Some(r) = app.disp.ptr_shown.take() {
                app.disp.blit(t, r);
            }
            let (dx, dy, _dz, b) = app.hid.inp.take_ptr();
            if dx != 0 || dy != 0 {
                let (sens, scl) = (
                    app.hid.inp.st.mcfg.sens,
                    (app.disp.mn.h / 540).max(1) as i32,
                );
                app.menu.ptr_x =
                    (app.menu.ptr_x + dx * sens * scl / 100).clamp(0, app.disp.mn.w as i32 - 1);
                app.menu.ptr_y =
                    (app.menu.ptr_y + dy * sens * scl / 100).clamp(0, app.disp.mn.h as i32 - 1);
            }
            let usable = app.hid.inp.st.set.count() > 0 && app.hid.inp.st.mcfg.on;
            rclick_menu = usable && app.hid.inp.msx_port() < 0 && b & !app.menu.ptr_btn & 2 != 0;
            app.menu.ptr_btn = b;
            // 마우스를 왼쪽 위 구석으로 올려 0.3 초 머물면 메뉴 (MSX 마우스로 쓰는 중에도 — 스쳐 지나가면 안 열림). 메뉴·창이 닫힌 뒤에는 구석을 한 번 벗어나야 다시
            let zone = 8 * (app.disp.mn.h / 540).max(1) as i32;
            if !usable || app.menu.ptr_x >= zone || app.menu.ptr_y >= zone {
                app.menu.corner = (0, true);
            } else if app.menu.corner.1 {
                let now = hal::time::tsc();
                if app.menu.corner.0 == 0 {
                    app.menu.corner.0 = now;
                } else if now.wrapping_sub(app.menu.corner.0) >= tsc_hz * 3 / 10 {
                    app.menu.corner = (0, false);
                    corner_menu = true;
                }
            }
        }
        if jo.select {
            app.misc.mode = app.misc.mode.toggled();
        }
        app.m.dev.io.joy = jo.port; // 키보드 조이스틱·USB 게임패드 → MSX 조이스틱 포트 A·B (9.0.23 `update_joystick`)
        app.m.dev.io.mouse_port = app.hid.inp.msx_port();
        if let Some(mv) = mv {
            app.m.dev.mouse_input(mv.dx, mv.dy, mv.buttons); // 이동·단추를 쌓아 두면 MSX 프로그램이 8번 핀을 바꿀 때 4비트씩 읽어 간다
        }
        let pz = app.prof.now();
        bootlog::run_beat(2);
        img_io_sync(
            &mut app.m,
            app.link.hard.is_some(),
            usbio.as_mut().map(|s| -> &mut io_boot::Storage { s }),
            tsc_hz,
        );
        state_step(
            &mut app.stsave,
            usbio.as_mut(),
            &mut app.link.fwv,
            tsc_hz,
            app.m.frame,
        );
        // 기본 폴더: 첫 프레임이 나간 뒤부터 조금씩
        if app.pace.frames > 0
            && !def_dirs.done()
            && let Some(v) = vol_of(&mut usbio, &mut app.link.fwv)
        {
            usbmenu::default_dirs_step(&mut def_dirs, v, tsc_hz);
        }
        // 뒤에서 쓰던 상태 저장이 끝남: 결과 글을 띄우고, 그동안 눌러 둔 상태 단축키를 이어서
        match usbio.as_mut() {
            Some(s) => app.shot_step(t, tsc_hz, Some(s)),
            None => {
                let mut fwv = app.link.fwv.take();
                let v = fwv.as_deref_mut().map(|f| f as &mut dyn usbmenu::Vol);
                app.shot_step(t, tsc_hz, v);
                app.link.fwv = fwv;
            }
        }
        state_say(&mut app.stsave, &mut app.disp.toast); // 창 안에서 끝났으면 거기서 이미 알림
        if let Some(r) = app.stsave.as_mut().and_then(stsave::StSave::take_done) {
            if st_log_n < st_log.len() {
                st_log[st_log_n] = (r.text(), app.m.frame, app.m.cpu.pc);
                st_log_n += 1;
            }
            pending_act = pending_act.or(app.st_queued.take());
        }
        if let Some(st) = usbio.as_mut() {
            // 서비스 완료 큐는 여기서 한 번만 비워 하드디스크 캐시·플로피 저장에 갈라 준다(서로의 완료를 훔치지 않게)
            bootlog::run_beat(3);
            usbmenu::pump(st, app.link.hard.as_mut(), app.link.disk_sync.as_mut());
            if st.net_event() {
                msx::net_event(&mut app.m); // 네트워크: 자료가 왔거나 망 상태가 바뀜 → 카드 IRQ
            }
            if let Some(b) = app.link.bhd.as_mut() {
                b.service(&mut app.m.dev.media.ide); // 새 구조: 서버 응답·IDE 가 올려 둔 요청 (기다리지 않음)
            }
            if let Some(hd) = app.link.hard.as_mut() {
                hd.service(st, &mut app.m.dev.media.ide); // IDE 가 맡긴 섹터 일을 USB 로 (기다리지 않음)
                hd.service_img(st, &mut app.m.dev.media.vhd.img); // 가상 하드 카트리지로 이은 이미지(vhd_img)의 섹터 일도
            }
            if let Some(ds) = app.link.disk_sync.as_mut() {
                bootlog::run_beat(4);
                ds.tick(st, &mut app.m.dev.media.fdc.drv, f0, tsc_hz); // 바뀐 디스크 섹터를 USB 로 (기다리지 않음)
            }
            if !shell::doneroute::bg_busy() // 상태를 쓰는 중에는 SRAM 쓰기(끝을 기다림)를 미룬다
                && let Some(sc) = app.misc.sram_ctl.as_mut()
            {
                sc.tick(
                    &mut app.m,
                    f0,
                    tsc_hz,
                    &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                    &mut *st,
                ); // 바뀐 카트리지 SRAM·플래시를 USB 로 (바뀐 지 2 초 뒤)
            }
        } else {
            app.sram_tick_fw(f0, tsc_hz, name); // 펌웨어 길: 같은 일을 펌웨어 파일 쓰기로
        }
        // 상태 불러오기 (9.0.23 `state_load_from`): 파일을 읽고, 카트리지·디스크·테이프를 저장 때와 같게 다시 꽂은 뒤 기계를 덮는다. 앞의 상태 저장이 쓰는 중이면 끝난 뒤에
        if !app.stsave.as_ref().is_some_and(stsave::StSave::busy)
            && let Some(path) = app.st_load.take()
        {
            if st_buf.is_none() {
                st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                    .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
            }
            let vsel: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                Some(s) => Some(s as &mut dyn usbmenu::Vol),
                None => app
                    .link
                    .fwv
                    .as_deref_mut()
                    .map(|f| f as &mut dyn usbmenu::Vol),
            };
            match (vsel, st_buf.as_mut()) {
                (None, _) => app.disp.toast.f(S::MbNoUsb, format_args!("")),
                (_, None) => app.disp.toast.f(S::NoMemory, format_args!("")),
                (Some(st), Some((buf, scratch))) => {
                    let speed = (app.pace.speed_pct, app.pace.speed_max);
                    macro_rules! media_now {
                        () => {
                            fill_media(
                                &mut media,
                                &app.m,
                                &app.cs.specials.present_kinds(&app.m),
                                &app.cs.boot_sp,
                                &app.cs.sram_rom,
                                &app.cs.sram_special,
                                core::str::from_utf8(&app.cs.tape_name.0[..app.cs.tape_name.1])
                                    .unwrap_or(""),
                                scsi,
                                slot_exp,
                                speed,
                            )
                        };
                    }
                    media_now!();
                    let mut reinserted = false;
                    let mut head = None;
                    let r = blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                        if let Some(s) = st.storage() {
                            usbmenu::finish_all(
                                s,
                                &mut app.m.dev.media.fdc.drv,
                                app.link.hard.as_mut(),
                                app.link.disk_sync.as_mut(),
                                tsc_hz,
                            );
                        }
                        let size = match read_state(st, tsc_hz, scratch, buf, path.as_str()) {
                            Ok(n) => n,
                            Err(e) => return e,
                        };
                        if let Some(h) = state_head(&buf[..size])
                            && (h.ver <= 1
                                || h.v9968 == media.v9968
                                || msx::can_set_vdp_v9968(&app.m, h.v9968))
                            && let Some(plan) = media.reinsert_plan(&h)
                            && plan != shell::stfile::Reinsert::default()
                        {
                            let mut x = Reins {
                                cart_buf: &mut cart_buf[..],
                                arc: &mut pers.arc,
                                rt_bufs: &mut rt_bufs,
                                rt_dbs: &mut rt_dbs,
                                ini: &ini,
                                vhd_on: &mut vhd_on,
                                prof: &mut spec.prof,
                                native_sub,
                                slot_exp: &mut slot_exp,
                                slot_expanded: &mut slot_expanded,
                                len_a: &mut len_a,
                                len_b: &mut len_b,
                                name,
                                disk_write,
                            };
                            reinserted = reinsert_media(
                                &mut app.m,
                                &mut app.cs,
                                app.misc.sram_ctl.as_mut(),
                                &mut app.cur,
                                t,
                                tsc_hz,
                                st,
                                scratch,
                                &plan,
                                &h,
                                &mut x,
                            );
                            if reinserted {
                                media.set_disk_a(
                                    core::str::from_utf8(&app.cs.pick_name[..len_a]).unwrap_or(""),
                                );
                                media.set_disk_b(
                                    core::str::from_utf8(&app.cs.pick_name_b[..len_b])
                                        .unwrap_or(""),
                                );
                                if disk_write {
                                    let a = (len_a > 0).then(|| {
                                        core::str::from_utf8(&app.cs.pick_name[..len_a])
                                            .unwrap_or("?")
                                    });
                                    let b = (len_b > 0).then(|| {
                                        core::str::from_utf8(&app.cs.pick_name_b[..len_b])
                                            .unwrap_or("?")
                                    });
                                    app.link.disk_sync = Some(usbmenu::DiskSync::new(a, b));
                                }
                                media_now!();
                            }
                        }
                        let (r, h) = load_state(&mut app.m, &media, &buf[..size]);
                        if h.is_some() {
                            snd_apply(
                                t,
                                tsc_hz,
                                &mut app.m,
                                &mut app.cs.specials,
                                Some(&mut *st),
                                &mut app.audio.mixer,
                                &mut app.cur,
                            ); // 믹서 값은 껍데기 설정 그대로, 소리 탭 스위치도 다시
                            midi_attach_of!(app);
                        }
                        head = h;
                        r
                    });
                    if reinserted {
                        if head.is_some() {
                            app.misc.mode = app.misc.mode.with_paused(false); // 9.0.23 state_load_from: run_state = RUN_ON
                        } else {
                            msx::reset(&mut app.m); // 카트리지를 바꿨는데 상태를 못 덮음: 바뀐 매체로 새로 켬
                        }
                    }
                    speed_from!(head);
                    app.disp.toast.state_loaded(r, path.name());
                    // 직렬 기록은 끝낼 때 (실행 중 콘솔에 쓰면 MSX 화면 위에 글자가 찍힘)
                    if st_log_n < st_log.len() {
                        st_log[st_log_n] = (r, app.m.frame, app.m.cpu.pc);
                        st_log_n += 1;
                    }
                    app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                    app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                }
            }
        }
        app.prof.since(Zone::Usb, pz);
        let before = app.m.dev.io.kbd;
        app.hid.kb.rctrl_kanji = app.m.dev.io.kanji_hi_mask == 0x7F; // 대우 CPC-400 계열: RCtrl = 한자 변환 (9.0.23 key_event — 대조 점검 55번)
        app.hid.kb.frame(
            ms(f0),
            app.m.frame,
            &app.m.dev.io.row_reads,
            &mut app.hid.kbd16,
        );
        app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
        // DEL 부팅 기록 (가상 하드): Del 이 눌리고 떨어진 때, 드라이브 표를 만든 결과 — 바뀔 때만 한 줄
        if app.m.dev.vhd_on() {
            let held = app.m.dev.io.kbd[8] & 0x08 == 0;
            let now = (held, app.m.dev.media.vhd.boot_state(), app.m.dev.power_ons);
            if now != del_seen {
                del_seen = now;
                let (lay, latch, skip, n) = now.1;
                bootlog::diag_note(format_args!(
                    "delboot frame={} power_on={} del={} latch={} table={} skip_hd={} drives={} floppy_a={}",
                    app.m.frame,
                    now.2,
                    u8::from(held),
                    u8::from(latch),
                    u8::from(lay),
                    u8::from(skip),
                    n,
                    app.m.dev.media.fdc.drv[0].size
                ));
            }
        }
        for r in 0..11 {
            if app.m.dev.io.kbd[r] != before[r] && klog_n < klog.len() {
                klog[klog_n] = (
                    app.m.frame,
                    r as u8,
                    app.m.dev.io.kbd[r],
                    app.m.dev.io.row_reads[r],
                );
                klog_n += 1;
            }
        }
        // 키보드 단축키 앞에 마우스·터치 상태를 본다 (CTRL 눌러 둔 리셋·누르는 동안 최대 속도 — 9.0.23 `process_keys`)
        if app.m.dev.power_ons != power_seen {
            power_seen = app.m.dev.power_ons;
            ctrl_hold = ctrl_hold.max(boot_ctrl_of(app.cur.boot_ctrl));
            auto_ctrl.power_on();
            off_noticed = 0;
            app.menu.close_all();
            if app.midi.reopen {
                app.front_abandon(t); // 전면창의 파일 고르기에서 리셋 (2026-12-28: MSX 가 멈춘 채 남았음)
            }
            app.disp.behind_off();
        }
        shell::sndsw::carts_changed(
            &mut cart_seen,
            core::array::from_fn(|n| app.cs.specials.kind(n)),
            &mut app.cur,
            |d| app.romjob.wants.cancel(d),
        );
        let poked = app.m.dev.take_snd_poke() & !off_noticed;
        if let Some(&c) = Ch::ALL.iter().find(|&&c| poked & (1 << c as u32) != 0) {
            off_noticed |= 1 << c as u32;
            let mut w = Cursor {
                b: &mut app.disp.toast.buf,
                n: 0,
            };
            let _ = shell::sndsw::off_notice(&mut w, c);
            let n = w.n;
            app.disp.toast.post(n);
        }
        if ctrl_hold > 0 {
            ctrl_hold -= 1;
            app.m.dev.io.kbd[6] &= !0x02; // CTRL = 행 6 비트 1
        }
        if del_hold > 0 {
            del_hold -= 1;
            app.m.dev.io.kbd[8] &= !0x08; // DEL = 행 8 비트 3
        }
        if app.pace.turbo_hold
            && !shell::keys::held(&app.hid.kb.shortcuts, app.hid.kb.key_down(), Act::TurboHold)
        {
            app.pace.turbo_hold = false; // 누르던 키(LShift+F12)를 떼면 보통 속도로
            app.pace.target = hal::time::tsc();
            if let Some(h) = app.sd.dev.as_mut() {
                shell::audio::silence_ring(h);
            }
        }
        app.prof.ui_begin(); // 여기부터 아래 가상 하드 되쓰기 앞까지 = 단축키·메뉴·창 (그 안에서 돈 기계 프레임은 프로파일러가 뺌)
        // 패드 Start = 메뉴. 네트워크 롬(x86wifi)이 부팅 중 F2 를 받았으면 무선 네트워크 설정 창 (9.0.23 net_bootsetup → open_net(1))
        // 창이 받은 단축키가 먼저 (그 창은 이미 닫혔다)
        let act = if let Some(h) = app.menu.hot.take() {
            Some(h)
        } else {
            app.hid
                .kb
                .take_action()
                .or((jo.start || rclick_menu || corner_menu).then_some(Act::Menu))
                .or((io_boot::NetProxy::boot_setup_pending() || app.m.dev.net_boot_setup_pending()).then_some(Act::NetWifi))
                .or_else(|| pending_act.take())
                .or(app.ov_act.take())
        };
        if let Some(a) = act {
            bootlog::diag_note(format_args!("act: {a:?}"));
        }
        if app.hid.kb.take_mute_undo() {
            app.mute_undo(); // LAlt+↑+↓ 같이 (9.0.23 key_event 4.0.34): 음량은 먼저 누른 음량 키 앞으로, 무음은 그 앞 값의 반대로
        }
        if act == Some(Act::Menu) {
            app.menu.slot_back = None;
            (app.menu.disk_back, app.menu.disk_next) = (None, None);
            app.menu.hard_back = None;
            app.menu.tape_back = None;
            (app.menu.props_back, app.menu.props_hold) = (false, None);
            (app.menu.ret, app.menu.ret_snap) = (None, None); // F10 = 모두 닫고 메뉴 (돌아갈 창 없음)
        }
        // 속성 창의 기종 고르기를 고르지 않고 닫았으면 속성 창으로 (기종을 골랐으면 다시 시작하므로 여기 오지 않음)
        let act = act.or_else(|| {
            app.menu.props_hold = None;
            core::mem::take(&mut app.menu.props_back).then_some(Act::PropsEmu)
        });
        // 슬롯 창에서 나갔던 일(파일 고르기·꺼내기·특수·최근)이 끝났으면 슬롯 창으로
        let act = act.or_else(|| {
            (app.menu.slot_back.is_some() && app.menu.back.is_none()).then_some(Act::Slots)
        });
        // 디스크 창에서 나갔던 일(파일 고르기·꺼내기·다음 디스크·최근)이 끝났으면 디스크 창으로
        let act = act.or_else(|| {
            ((app.menu.disk_back.is_some() || app.menu.disk_next.is_some())
                && app.menu.back.is_none())
            .then_some(Act::Disks)
        });
        // 하드 디스크 창에서 나갔던 일(파일 고르기·꺼내기)이 끝났으면 하드 디스크 창으로
        let act = act.or_else(|| {
            (app.menu.hard_back.is_some() && app.menu.back.is_none()).then_some(Act::HardWin)
        });
        // 카세트 창에서 나갔던 일(카세트 탐색기·최근 테이프)이 끝났으면 카세트 창으로
        let act = act.or_else(|| {
            (app.menu.tape_back.is_some() && app.menu.back.is_none()).then_some(Act::TapeWin)
        });
        // MIDI 전면창에서 나갔던 파일 고르기가 끝났으면 전면창으로
        let act = act.or_else(|| core::mem::take(&mut app.menu.front_back).then_some(Act::MidiFront));
        // 창이 받은 단축키 일이 끝났으면 그 창(직전 일)으로 (9.0.23 `ui_ret_restore`)
        let ret = if act.is_none()
            && app.menu.back.is_none()
            && app.menu.slot_back.is_none()
            && app.menu.disk_back.is_none()
            && app.menu.disk_next.is_none()
            && app.menu.hard_back.is_none()
            && app.menu.tape_back.is_none()
        {
            app.menu.ret.take()
        } else {
            None
        };
        let act = act.or(ret);
        let mut run: Option<Act> = act.filter(|a| *a != Act::Menu); // 단축키·메뉴에서 고른 동작 (아래 동작 처리가 받음)
        app.want = Want::default(); // 이번 프레임에 고를 USB 고르기 창 일 (아래 고르기 창 블록이 받음)
        let choice: Option<Win> = run.and_then(Win::of_act); // 창을 여는 동작은 아래 창 블록이 같은 창으로 받음
        // 메뉴를 둔 채 한 동작(keep)·메뉴에서 연 창을 Esc 로 닫은 뒤: 그 메뉴를 그대로 다시 연다. 그 사이 단축키가 왔으면 그것부터 (메뉴는 다음 프레임), F10 이면 닫음
        if act == Some(Act::Menu) {
            app.menu.back = None;
        }
        let mut reopen = if run.is_none() {
            app.menu.back.take()
        } else {
            None
        };
        // 미디어·테이프 위치 단축키 (9.0.23 `pop_media`·`menu_open_tpos`): 그 하위 메뉴를 펼친 채 F10 메뉴를 연다
        if matches!(run, Some(Act::Media)) {
            use shell::menubar::Menu;
            let env = app.mb_env(&MbIn {
                len: (len_a, len_b),
                hard: media.hard(),
                hd2: hd2_cur.as_str(),
                ini: &ini,
                tape_port,
                name,
                turbo_r: spec.prof.s1990,
            });
            let path: &[Menu] = if run == Some(Act::Media) {
                &[Menu::Media]
            } else if env.tape_n > 0 {
                &[Menu::Media, Menu::Tape, Menu::TapePos]
            } else {
                &[Menu::Media, Menu::Tape]
            };
            let mut b = app.menu.mem;
            b.open_path(path, &env);
            (reopen, run) = (Some(b), None);
        }
        app.menu.snap = if ret.is_some() {
            app.menu.ret_snap.take()
        } else {
            None
        }; // 돌아온 창은 그 창을 연 메뉴로 Esc
        let win_back = true; // 메뉴에서 연 창을 Esc·닫기로 나감 (9.0.23 dialog_back) — 상태 슬롯을 골라 끝낸 것은 아님 (dialog_done)
        let uirun = match (act == Some(Act::Menu), reopen, choice) {
            (true, _, _) => UiRun::Menu,
            (_, Some(_), _) => UiRun::Reopen,
            (_, _, Some(w)) => UiRun::Win(w),
            _ => UiRun::Idle,
        };
        if uirun != UiRun::Reopen {
            app.disp.behind_off(); // 메뉴로 돌아가지 않으면 메뉴 옆 창 방식도 끝
        }
        // 창·동작·저장이 기본 폴더를 쓸 수 있으니 아직 남았으면 먼저 마저 만든다. 메뉴·파일 고르기를 여는 것은 기다리지 않는다(뒤에서 마저 만듦)
        macro_rules! dirs_first {
            () => {
                if !def_dirs.done()
                    && (run.is_some_and(Act::needs_default_dirs)
                        || app.prn.len > 0
                        || app.audio.midi_out.flush_due
                        || app.misc.rec_full.0
                        || app.misc.rec_full.1)
                    && let Some(v) = vol_of(&mut usbio, &mut app.link.fwv)
                {
                    blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                        usbmenu::default_dirs_finish(
                            &mut def_dirs,
                            v,
                            app.link.hard.as_mut(),
                            app.link.disk_sync.as_mut(),
                            tsc_hz,
                        )
                    });
                }
            };
        }
        dirs_first!();
        if uirun != UiRun::Idle {
            let mut ur = UiRunVals {
                run,
                choice,
                win_back,
                mk: MenuKeys::default(),
                sc: (app.disp.mn.h / 540).max(1),
            };
            app.win_dispatch(
                &mut UiLoc {
                    live: LiveLoc {
                        usbio: &mut usbio,
                        set_scratch: &mut set_scratch,
                        env: frame_env!(),
                    },
                    pers: &mut pers,
                    st_buf: &mut st_buf,
                    st_log: &mut st_log,
                    st_log_n: &mut st_log_n,
                    about_mem: &mut about_mem,
                    diag_buf: &mut diag_buf,
                    midi_mix: &mut midi_mix,
                    video: &mut video,
                    spec: &mut spec,
                    media: &mut media,
                    slot_exp: &mut slot_exp,
                    slot_expanded: &mut slot_expanded,
                    hd2_cur: &hd2_cur,
                    ini: &ini,
                    tape_port,
                    native_sub,
                    vid_outs,
                    cart_buf: &mut cart_buf[..],
                    rt_bufs: &mut rt_bufs,
                    rt_dbs: &mut rt_dbs,
                    vhd_on: &mut vhd_on,
                    fw_host_p: &mut fw_host_p,
                    dg: DiagConst {
                        disk_write,
                        ps2: (ps2.present, ps2.detached),
                        n_usb,
                        mkbd,
                        b2c,
                        key_layout,
                        mm_w,
                        mm_h,
                        blt_us,
                        copy_us,
                        wc_pages: u64::from(wc_pages),
                        scsi,
                    },
                },
                &mut ur,
                uirun,
                reopen,
            );
            run = ur.run;
            dirs_first!(); // 메뉴에서 고른 일
            f0 = hal::time::tsc();
        }
        // ---- 단축키·메뉴에서 고른 동작 처리 (9.0.23 `do_action`). 창을 여는 동작은 위 창 블록이 이미 했다.
        // 녹음·녹화 버퍼가 가득 찼으면 저장하고 끝낸다 (9.0.23 `rec_feed`: 가득 참 → 저장하고 끝)
        if core::mem::take(&mut app.misc.rec_full.0) && app.rec.wav.is_some() && run.is_none() {
            run = Some(Act::AudioRec);
        }
        if core::mem::take(&mut app.misc.rec_full.1) && app.rec.vid.is_some() && run.is_none() {
            run = Some(Act::VidRec);
        }
        // .mid 녹음기 (E-18, 9.0.23 `midi_flush`): 모은 것을 `Audio\MIDI_####.mid` 로 저장
        macro_rules! midi_rec_save {
            () => {
                midi_rec_save(
                    t,
                    &mut midi_smf,
                    &mut app.audio,
                    &mut app.disp.toast,
                    |data, nm| {
                        blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            with_sink(
                                t,
                                tsc_hz,
                                vol_of(&mut usbio, &mut app.link.fwv),
                                &mut app.link.cap_scratch,
                                shell::wnote::What::Audio,
                                None, // 이름을 바로 알려야 해서 그 자리에서 씀 (작은 파일)
                                |sink| capsave::midi_finish(sink, data, nm),
                            )
                        })
                    },
                )
            };
        }
        // 옵션>화면>VDP 종류를 바꾸고 옵션 창을 닫음: 칩 종류·위쪽 VRAM·포트가 기계를 만들 때 정해지므로, 기종을 다시 시작해 새 종류로 켠다 (기종 바꾸기와 같은 길, 설정은 그 길이 저장)
        // 이 바퀴에 끝내기·PC 재시작 동작이 걸려 있으면 그쪽이 이긴다 (끝내기를 눌렀는데 재시작이 되지 않게)
        if app.cur.vdp_kind.unwrap_or(0).min(2) != app.vdp_boot
            && !matches!(run, Some(Act::Exit | Act::Reboot))
        {
            app.exit_silence(&mut usbio);
            if app.audio.midi_out.rec_pending() {
                midi_rec_save!();
            }
            switch_to = Some(name);
            same_restart = true; // 같은 기종 다시 시작 — 하드 이미지를 그대로 이어 켬
            app.misc.mode = Mode::Quit;
            continue;
        }
        if app.audio.midi_out.flush_due && run.is_none() {
            midi_rec_save!(); // 가득 찼거나 5 초 조용함 (9.0.23 `midi_frame`)
        }
        // 인쇄 내용이 있으면 USB 의 Printer\PRN_####.txt|.prn 에 저장하고 알림 글을 돌려준다 (없으면 `None`). 저장에 실패해도 버린다 (9.0.23 `prn_flush`)
        macro_rules! prn_flush {
            () => {
                app.prn.flush(t, &mut st_buf, |raw, text, stage, scratch| {
                    blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                        with_tool_host(
                            vol_of(&mut usbio, &mut app.link.fwv),
                            tsc_hz,
                            scratch,
                            media_in_use(&app.link.hard, &app.link.disk_sync, len_a, len_b),
                            &mut app.link.usb_ejected,
                            |ph| shell::prnwin::save_job(ph, raw, text, stage),
                        )
                    })
                })
            };
        }
        // 프린터 자동 저장 (9.0.23 `prn_frame`): 5 초 동안 새 바이트가 없거나 버퍼가 가득 차면 저절로 저장 (`prn_flush(0)`).
        // PrnPreview: 0 팝업 없음, 1 쪽이 2 이상일 때만 팝업, 2 늘 팝업. 저장에 실패하면 9.0.23 처럼 버린다.
        if run.is_none() && app.prn.len > 0 {
            let now_ms = (hal::time::tsc() / (tsc_hz / 1000).max(1)) as u32;
            if (app.prn.len >= app.prn.buf.len() || now_ms.wrapping_sub(app.prn.last_ms) >= 5000)
                && now_ms.wrapping_sub(app.prn.try_ms) >= 5000
            {
                app.prn.try_ms = now_ms;
                if let Some(t) = prn_flush!() {
                    app.disp.toast.s(t.as_str());
                    let ok = !t.as_str().starts_with(tr(S::PrnFail));
                    let fresh = app.prn.pv_last_len > core::mem::take(&mut app.prn.seen);
                    if ok
                        && fresh
                        && app.prn.preview != 0
                        && (app.prn.preview == 2
                            || shell::printpage::pages(&app.prn.buf[..app.prn.pv_last_len]) >= 2)
                    {
                        pending_act = Some(Act::PrnView);
                    }
                }
            }
        }
        if let Some(a) = run {
            match a {
                _ if Win::of_act(a).is_some() => {}
                Act::IconsToggle => {
                    // F6 (9.0.23 `A_ICONS_TOGGLE`): 보이기(3 초) → 계속 보이기 → 숨기기 → 보이기
                    let md = app.disp.icons.toggle();
                    app.disp.scr.invalidate_margins();
                    app.cur.video = video.to_cfg(app.disp.icons.always);
                    app.disp.toast.f(
                        match md {
                            shell::status::IconsMode::On => S::FxIconsOn,
                            shell::status::IconsMode::Always => S::FxIconsAlways,
                            shell::status::IconsMode::Off => S::FxIconsOff,
                        },
                        format_args!(""),
                    );
                }
                Act::RunPause => {
                    app.misc.mode = app.misc.mode.toggled();
                    if app.misc.mode.paused() {
                        if let Some(h) = app.sd.dev.as_mut() {
                            shell::audio::silence_ring(h);
                        }
                        app.disp.toast.f(S::MbPaused, format_args!(""));
                    } else {
                        app.disp.toast.until = 0;
                        app.pace.target = hal::time::tsc();
                    }
                }
                Act::HardReset | Act::ResetCtrl | Act::FullReset => {
                    if a != Act::FullReset && app.m.dev.io.tape.loaded() {
                        app.m.dev.io.tape.rewind(); // 9.0.23 A_HARD_RESET·A_RESET_CTRL 4.0.34: 다시 켜면 테이프도 처음부터 (RUN"CAS:" 장치 오류 — 대조 점검 50번)
                    }
                    if a == Act::FullReset {
                        for n in 0..msx::CART_SLOTS {
                            sram_save_slot!(n); // 9.0.23 cart_remove: SRAM 먼저
                            app.cs.specials.eject(&mut app.m, n);
                        }
                        app.cs.sram_rom = [([0u8; io_svc::PATH_MAX], 0); msx::CART_SLOTS]; // 9.0.23 cart_path[n][0] = 0
                        app.cs.sram_special = [false; msx::CART_SLOTS];
                    }
                    msx::reset(&mut app.m); // 9.0.23 `power_on` → `msx_reset`: RAM 도 지움
                    app.misc.mode = app.misc.mode.with_paused(false);
                    app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                    app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                    ctrl_hold = boot_ctrl_of(app.cur.boot_ctrl); // 9.0.23 `fw_boot_ctrl`
                    if a == Act::ResetCtrl {
                        ctrl_hold = ctrl_hold.max(CTRL_HOLD); // 디스크 롬이 키를 볼 때까지
                    }
                    app.disp.toast.f(
                        if a == Act::FullReset {
                            S::MbFullDone
                        } else {
                            S::MbHardDone
                        },
                        format_args!(""),
                    );
                }
                Act::SoftReset => {
                    msx::soft_reset(&mut app.m); // 9.0.23 `msx_soft_reset`: RAM 은 그대로
                    app.menu.close_all(); // 하드 리셋은 켜기 횟수를 보고 닫음 (소프트 리셋은 횟수에 안 들어감)
                    if app.midi.reopen {
                        app.front_abandon(t);
                    }
                    app.disp.behind_off();
                    app.misc.mode = app.misc.mode.with_paused(false);
                    app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                    app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                    app.disp.toast.f(S::MbSoftDone, format_args!(""));
                }
                Act::VolUp | Act::VolDown | Act::Mute => app.vol_act(a),
                Act::SpeedNormal
                | Act::SpeedUp
                | Act::SpeedDown
                | Act::SpeedMax
                | Act::Speed2x
                | Act::Speed4x
                | Act::TurboHold => {
                    match a {
                        Act::SpeedNormal => {
                            app.pace.speed_pct = 100;
                            app.pace.speed_max = false;
                        }
                        Act::SpeedUp => app.pace.speed_pct = (app.pace.speed_pct + 5).min(1000),
                        Act::SpeedDown => {
                            app.pace.speed_pct = app.pace.speed_pct.saturating_sub(5).max(10)
                        }
                        Act::SpeedMax => app.pace.speed_max = !app.pace.speed_max,
                        Act::Speed2x | Act::Speed4x => {
                            app.pace.speed_pct = if a == Act::Speed2x { 200 } else { 400 };
                            app.pace.speed_max = false;
                            app.pace.turbo_hold = false;
                        }
                        _ => app.pace.turbo_hold = true,
                    }
                    if let Some(h) = app.sd.dev.as_mut() {
                        shell::audio::silence_ring(h); // 속도가 바뀌면 소리를 끊고 새 박자로
                    }
                    app.pace.target = hal::time::tsc();
                    app.perf.resume(app.pace.target);
                    if app.pace.speed_max || app.pace.turbo_hold {
                        app.disp.toast.f(S::MbSpeedMaxt, format_args!(""));
                    } else {
                        app.disp
                            .toast
                            .f(S::MbSpeedPct, format_args!("{}", app.pace.speed_pct));
                    }
                }
                Act::Slots => {
                    let back = app.menu.slot_back.take();
                    if back.is_none() {
                        app.menu.slot_menu = app.menu.snap.take();
                        app.menu.slot_base = core::array::from_fn(|i| app.slot_sig(i));
                    }
                    let env = app.mb_env(&MbIn {
                        len: (len_a, len_b),
                        hard: media.hard(),
                        hd2: hd2_cur.as_str(),
                        ini: &ini,
                        tape_port,
                        name,
                        turbo_r: spec.prof.s1990,
                    });
                    let mut picked = None;
                    let out = app.slot_window(&mut live_loc!(), back, &env, &mut picked);
                    f0 = hal::time::tsc();
                    if let Some((ev, n)) = out {
                        use shell::slotwin::Event;
                        app.menu.slot_back = Some((n, app.slot_sig(usize::from(n))));
                        match ev {
                            Event::Insert(_) => app.want.cart = Some(n),
                            Event::Eject(_) => pending_act = Some(Act::CartEject(n)),
                            Event::Pick(_, i) => {
                                pending_act = Some(Act::Recent(shell::recent::menu_of_cart(n), i))
                            }
                            Event::Special(_) => pending_act = picked,
                            // F5: 창을 닫고 MSX 를 다시 시작해 실행
                            Event::Run(_) => {
                                msx::reset(&mut app.m);
                                app.misc.mode = app.misc.mode.with_paused(false);
                                (app.menu.slot_back, app.menu.slot_menu) = (None, None);
                            }
                            _ => app.menu.slot_back = None,
                        }
                    } else if app.menu.slot_base != core::array::from_fn(|i| app.slot_sig(i)) {
                        // Esc: 꽂은 것이 달라졌으면 MSX 를 다시 시작
                        msx::reset(&mut app.m);
                        app.misc.mode = app.misc.mode.with_paused(false);
                        app.menu.slot_menu = None;
                        f0 = hal::time::tsc();
                    } else {
                        // Esc: 달라진 것이 없으면 그냥 이전 위치로 (슬롯 창을 연 메뉴)
                        app.menu.back = app.menu.slot_menu.take();
                        f0 = hal::time::tsc();
                    }
                }
                Act::Disks => {
                    let (back, next) = (app.menu.disk_back.take(), app.menu.disk_next.take());
                    if back.is_none() && next.is_none() {
                        app.menu.disk_menu = app.menu.snap.take();
                    }
                    if st_buf.is_none() {
                        st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    let out = match st_buf.as_mut() {
                        Some((_, scratch)) => app.disk_window(
                            &mut live_loc!(),
                            (len_a, len_b),
                            back,
                            next,
                            &mut scratch[..],
                        ),
                        None => {
                            app.disp.toast.f(S::NoMemory, format_args!(""));
                            None
                        }
                    };
                    f0 = hal::time::tsc();
                    if let Some((ev, d)) = out {
                        use shell::diskwin::Event;
                        let len = if d == 0 { len_a } else { len_b };
                        app.menu.disk_back = Some((d, app.disk_sig(usize::from(d), len)));
                        match ev {
                            Event::Insert(_) => app.want.disk = Some(d),
                            Event::Eject(_) => pending_act = Some(Act::DiskEject(d)),
                            Event::Pick(_, i) => pending_act = Some(Act::Recent(4 + (d & 1), i)),
                            // 옛 장이 보관함에 꽂힘: 다음 디스크로 바꾼 뒤 창을 다시 열어 새 장이 나와 들어감
                            Event::Next(_) => {
                                pending_act = Some(Act::DiskNext(d));
                                (app.menu.disk_back, app.menu.disk_next) = (None, Some(d));
                            }
                            // F5: 창을 닫고 MSX 를 다시 시작해 넣은 디스크로 부팅
                            Event::Run(_) => {
                                msx::reset(&mut app.m);
                                app.misc.mode = app.misc.mode.with_paused(false);
                                (app.menu.disk_back, app.menu.disk_menu) = (None, None);
                            }
                            _ => app.menu.disk_back = None,
                        }
                    } else {
                        // Esc: 디스크 창을 연 메뉴로
                        app.menu.back = app.menu.disk_menu.take();
                    }
                }
                Act::HardWin => {
                    let back = app.menu.hard_back.take();
                    if back.is_none() {
                        app.menu.hard_menu = app.menu.snap.take();
                    }
                    let st = app.hard_state(media.hard(), hd2_cur.as_str(), &ini, disk_write);
                    if back.is_none() {
                        app.menu.hard_sig0 = Some(st.sig());
                    }
                    let out = app.hard_window(&mut live_loc!(), st, back);
                    f0 = hal::time::tsc();
                    if let Some(ev) = out {
                        use shell::hardwin::Event;
                        // 떠날 때의 모양: 아래 일을 하기 전 (돌아오면 달라진 칸이 들어가는 움직임)
                        app.menu.hard_back = Some((ev.unit().unwrap_or(0), st.sig()));
                        match ev {
                            Event::Insert(n) => (app.want.media, app.want.hd2) = (true, n == 1),
                            Event::Eject(n) => {
                                app.menu.quiet_eject = true; // 창에서 꺼낼 때는 다시 시작하지 않음
                                pending_act = Some(Act::HdEject(n));
                            }
                            Event::Vhd(i) => (app.want.media, app.want.vhd) = (true, Some(i)),
                            Event::VhdOff(i) => {
                                if let Some(s) = usbio.as_mut() {
                                    blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                                        usbmenu::finish_all(
                                            s,
                                            &mut app.m.dev.media.fdc.drv,
                                            app.link.hard.as_mut(),
                                            app.link.disk_sync.as_mut(),
                                            tsc_hz,
                                        )
                                    });
                                }
                                app.vhd_disconnect(
                                    &mut vhd_loc!(),
                                    t,
                                    tsc_hz,
                                    usize::from(i),
                                    true,
                                ); // 창에서 끊을 때는 다시 시작하지 않음
                            }
                            // F5: 창을 닫고 MSX 를 다시 시작해 넣은 하드로 부팅
                            Event::Run | Event::RunDisk => {
                                msx::reset(&mut app.m);
                                app.misc.mode = app.misc.mode.with_paused(false);
                                (app.menu.hard_back, app.menu.hard_menu, app.menu.hard_sig0) =
                                    (None, None, None);
                                if ev == Event::RunDisk {
                                    del_hold = CTRL_HOLD; // 부팅 내내 Del 을 눌러 둠 → 하드보다 디스켓 먼저
                                }
                            }
                            _ => app.menu.hard_back = None,
                        }
                    } else if app.menu.hard_sig0.take().is_some_and(|s0| s0 != st.sig()) {
                        // Esc: 창에서 하드를 넣거나 빼거나 연결·끊었으면 MSX 를 다시 시작해 바뀐 하드로 부팅하고 메뉴도 닫는다
                        msx::reset(&mut app.m);
                        app.misc.mode = app.misc.mode.with_paused(false);
                        app.menu.hard_menu = None;
                    } else {
                        // Esc: 바뀐 것이 없으면 하드 디스크 창을 연 메뉴로
                        app.menu.back = app.menu.hard_menu.take();
                    }
                }
                Act::TapeWin => {
                    let back = app.menu.tape_back.take();
                    if back.is_none() {
                        app.menu.tape_menu = app.menu.snap.take();
                    }
                    let out = app.tape_window(&mut live_loc!(), back);
                    f0 = hal::time::tsc();
                    if let Some(ev) = out {
                        use shell::tapewin::Event;
                        // 떠날 때의 모양: 아래 일을 하기 전 (돌아오면 달라졌으면 들어가는 움직임)
                        app.menu.tape_back = Some(app.tape_state().sig());
                        match ev {
                            Event::Insert => (app.want.media, app.want.tape) = (true, true),
                            Event::Pick(i) => pending_act = Some(Act::Recent(6, i)),
                            // 넣는 움직임을 보였으면 창을 닫고 직전 메뉴는 잊은 채 게임 화면(BASIC)으로
                            _ => (app.menu.tape_back, app.menu.tape_menu) = (None, None),
                        }
                    } else {
                        // Esc: 카세트 창을 연 메뉴로
                        app.menu.back = app.menu.tape_menu.take();
                    }
                }
                Act::CartInsert(n) => app.want.cart = Some(n),
                Act::DiskInsert(d) => app.want.disk = Some(d),
                // ---- 매체 동작 (3차 B2, 9.0.23 fe.c A_TAPE_*·A_DISK*_WP·A_DISK*_NEXT·A_HD_*)
                Act::TapeInsert | Act::HdInsert(0) if a != Act::TapeInsert || tape_port => {
                    (app.want.media, app.want.tape) = (true, a == Act::TapeInsert)
                }
                Act::HdInsert(1) => {
                    // 9.0.23 A_HD2_INSERT: 마스터가 있어야 함 (`action_state`: 마스터 없음·가상 하드 폴더가 있으면 흐리게 — 메뉴 줄이 흐려 보통 여기 안 옴)
                    if (app.link.hard.is_some() || app.link.bhd.is_some() || scsi_hd.is_some())
                        && !vhd_any!()
                    {
                        app.want.media = true;
                        app.want.hd2 = true;
                    }
                }
                Act::TapeInsert | Act::TapeNew if !tape_port => {
                    app.disp.toast.f(S::MbNoTape, format_args!(""))
                }
                Act::TapeEject => {
                    app.m.dev.io.tape.insert(None, 0); // 녹음한 것은 메모리에만 (이 판은 테이프를 USB 에 되쓰지 않음)
                    app.cs.tape_name.1 = 0;
                    app.disp.toast.f(S::MbTapeOut, format_args!(""));
                }
                Act::TapeRewind => {
                    if app.m.dev.io.tape.loaded() {
                        app.m.dev.io.tape.rewind();
                        app.disp.toast.f(S::MbTapeRew, format_args!(""));
                    }
                }
                Act::TapeNew => {
                    // 9.0.23 tape_new: 빈 테이프 1 MiB (C 는 CAS\NEWTAPE_날짜.cas 도 만듦 — 이 판은 메모리에만)
                    if let Some(buf) = hal::uefi::alloc_pages(t, 1 << 20, false) {
                        app.m.dev.io.tape.insert(Some(buf), 0);
                        app.cs.tape_name.1 = 0; // 메모리에만 있는 빈 테이프 — 파일 이름 없음
                        app.disp.toast.f(S::MbTapeBlank, format_args!(""));
                    } else {
                        app.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                }
                Act::DiskWp(d) => {
                    let d = usize::from(d) & 1;
                    let v = &mut app.m.dev.media.fdc.drv[d];
                    v.wp = !v.wp; // 9.0.23 A_DISKx_WP: 드라이브의 쓰기 보호 (DiskWrite 가 꺼져 있으면 바뀐 곳은 메모리에만)
                    app.disp.toast.f(
                        if v.wp { S::MbWpOn } else { S::MbWpOff },
                        format_args!("{}", if d == 0 { 'A' } else { 'B' }),
                    );
                }
                Act::DiskNext(d) => {
                    // 9.0.23 disk_next (LCtrl+F7 / LAlt+F7): 같은 폴더에서 다음 디스크 이미지 (번호 자리 차례, 없으면 이름순) — `shell::mediactl::next_disk`
                    let d = usize::from(d) & 1;
                    let (cur, cl) = if d == 0 {
                        (app.cs.pick_name, len_a)
                    } else {
                        (app.cs.pick_name_b, len_b)
                    };
                    if let Some(st) = usbio.as_mut() {
                        blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            usbmenu::finish_all(
                                st,
                                &mut app.m.dev.media.fdc.drv,
                                app.link.hard.as_mut(),
                                app.link.disk_sync.as_mut(),
                                tsc_hz,
                            )
                        });
                    }
                    let vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                        Some(s) => Some(s as &mut dyn usbmenu::Vol),
                        None => app
                            .link
                            .fwv
                            .as_deref_mut()
                            .map(|f| f as &mut dyn usbmenu::Vol),
                    };
                    if app.m.dev.media.fdc_kind != 0
                        && cl > 0
                        && let Some(v) = vol
                    {
                        let mut np = [0u8; io_svc::PATH_MAX];
                        match blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            extdev::disk_next(
                                t,
                                v,
                                tsc_hz,
                                core::str::from_utf8(&cur[..cl]).unwrap_or(""),
                                &mut np,
                                |v, scr, p| {
                                    media_file(t, v, tsc_hz, scr, &mut pers.arc, p, shell::menu::ARC_DISK, 0)
                                        .map(|(buf, n)| &mut buf[..n])
                                },
                            )
                        }) {
                            Ok((pl, buf)) => {
                                let wp = app.m.dev.media.fdc.drv[d].wp;
                                let _ = app.m.dev.media.fdc.eject(d);
                                app.m.dev.media.fdc.insert(d, buf, wp);
                                if d == 0 {
                                    app.cs.pick_name[..pl].copy_from_slice(&np[..pl]);
                                    len_a = pl;
                                } else {
                                    app.cs.pick_name_b[..pl].copy_from_slice(&np[..pl]);
                                    len_b = pl;
                                }
                                media.set_disk_a(if len_a > 0 {
                                    core::str::from_utf8(&app.cs.pick_name[..len_a]).unwrap_or("")
                                } else {
                                    ""
                                });
                                media.set_disk_b(if len_b > 0 {
                                    core::str::from_utf8(&app.cs.pick_name_b[..len_b]).unwrap_or("")
                                } else {
                                    ""
                                });
                                if disk_write {
                                    let a = (len_a > 0).then(|| {
                                        core::str::from_utf8(&app.cs.pick_name[..len_a])
                                            .unwrap_or("?")
                                    });
                                    let b = (len_b > 0).then(|| {
                                        core::str::from_utf8(&app.cs.pick_name_b[..len_b])
                                            .unwrap_or("?")
                                    });
                                    app.link.disk_sync = Some(usbmenu::DiskSync::new(a, b));
                                }
                                let nm = shell::mediactl::split_path(
                                    core::str::from_utf8(&np[..pl]).unwrap_or("?"),
                                )
                                .1;
                                let mut tw = Cursor {
                                    b: &mut app.disp.toast.buf,
                                    n: 0,
                                };
                                let _ = write!(
                                    tw,
                                    "{} {nm}",
                                    tr(if d == 0 { S::MbDiskA } else { S::MbDiskB })
                                );
                                let tn = tw.n;
                                app.disp.toast.post(tn);
                            }
                            Err(true) => app.disp.toast.f(S::MbDiskNoNext, format_args!("")),
                            Err(false) => app.disp.toast.f(S::MbLoadError, format_args!("")),
                        }
                    }
                }
                Act::Vhd(i) => {
                    // 9.0.23 A_VHD_C~H → `open_vhd_browser(drv)`: 하드 디스크 이미지가 있는데 이 드라이브가 연결돼 있지 않으면 거절. 아니면 같은 USB 고르기 창을 가상 하드 폴더 모드로
                    // (X86MSX.VHD 가 든 폴더에서 Enter = 이 드라이브에 연결(`vhd_connect`), Del = 이 드라이브 연결 끊기)
                    let i = usize::from(i);
                    let img = app.link.hard.is_some()
                        || app.link.bhd.is_some()
                        || scsi_hd.is_some()
                        || app.m.dev.media.vhd.img.on;
                    if i >= msx_core::vhd::VHD_N {
                    } else if img && ini.vhd_dir(i).is_none() {
                        app.disp.toast.f(S::MbVhdExclHd, format_args!(""));
                    } else {
                        app.want.media = true;
                        app.want.vhd = Some(i as u8);
                    }
                }
                Act::HdEject(0) => {
                    // 9.0.23 hd_eject_unit(0): 밀린 쓰기를 끝내고 IDE 마스터를 비운다 (SCSI 메모리 이미지는 끝낼 때 되씀 — 실행 중 빼기는 아직)
                    if let Some(st) = usbio.as_mut() {
                        blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            usbmenu::finish_all(
                                st,
                                &mut app.m.dev.media.fdc.drv,
                                app.link.hard.as_mut(),
                                app.link.disk_sync.as_mut(),
                                tsc_hz,
                            )
                        });
                    }
                    let quiet = core::mem::take(&mut app.menu.quiet_eject);
                    if hd_eject0!() {
                        app.disp.toast.f(S::MbHdOut, format_args!(""));
                        if app.reset.hd_eject && !quiet {
                            msx::reset(&mut app.m); // 9.0.23 A_HD_EJECT: `hd_reset_eject`(기본 꺼짐)이면 뺀 뒤 다시 시작(power_on)
                        }
                    }
                }
                Act::HdEject(1) => {
                    // 9.0.23 A_HD2_EJECT: hd_eject_unit(1) — 밀린 쓰기를 끝내고 IDE 슬레이브만 비운다
                    if let Some(st) = usbio.as_mut() {
                        blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            usbmenu::finish_all(
                                st,
                                &mut app.m.dev.media.fdc.drv,
                                app.link.hard.as_mut(),
                                app.link.disk_sync.as_mut(),
                                tsc_hz,
                            )
                        });
                    }
                    let quiet = core::mem::take(&mut app.menu.quiet_eject);
                    if hd_eject1!() {
                        app.disp.toast.f(S::MbHdOut, format_args!(""));
                        if app.reset.hd_eject && !quiet {
                            msx::reset(&mut app.m); // 9.0.23 A_HD2_EJECT: `hd_reset_eject`(기본 꺼짐)이면 뺀 뒤 다시 시작(power_on)
                        }
                    }
                }
                Act::CartEject(n) => {
                    let n = usize::from(n);
                    sram_save_slot!(n); // 9.0.23 cart_remove: SRAM 바뀐 내용 먼저
                    if app.cs.specials.eject(&mut app.m, n) {
                        if n < msx::CART_SLOTS {
                            app.cs.sram_rom[n].1 = 0; // 9.0.23 A_CARTn_EJECT: cart_path[n][0] = 0, cart_special[n] = 0
                            app.cs.sram_special[n] = false;
                        }
                        app.disp
                            .toast
                            .f(S::MbSlotEjected, format_args!("{}", n + 1));
                        // 9.0.23 A_CARTn_EJECT: '삽입 후 리셋'일 때만 다시 켬 (슬롯 2 강제 리셋은 꽂을 때만 — after_cart_insert)
                        // 슬롯 창에서 뺀 것은 리셋하지 않음 (창의 F5 로 직접)
                        if app.menu.slot_back.is_none() && app.reset.after_cart {
                            msx::reset(&mut app.m);
                            app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                            app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                        }
                    }
                }
                Act::DbRegister(n) => app.db_register(
                    t,
                    tsc_hz,
                    &mut usbio,
                    &mut set_scratch,
                    shell::gamedb::tier(&spec.prof),
                    usize::from(n),
                ),
                Act::ResetAfterInsert => app.reset.after_cart = !app.reset.after_cart,
                Act::DiskResetAfter => app.reset.after_disk = !app.reset.after_disk,
                Act::HdResetInsert => app.reset.hd_ins = !app.reset.hd_ins,
                Act::HdResetEject => app.reset.hd_eject = !app.reset.hd_eject,
                Act::VhdResetInsert => app.reset.vhd_ins = !app.reset.vhd_ins,
                Act::EjectAll | Act::DiskEject(_) => {
                    // 디스크: 바뀐 곳을 USB 에 다 쓴 뒤 뺀다
                    if let Some(st) = usbio.as_mut() {
                        blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                            usbmenu::finish_all(
                                st,
                                &mut app.m.dev.media.fdc.drv,
                                app.link.hard.as_mut(),
                                app.link.disk_sync.as_mut(),
                                tsc_hz,
                            )
                        });
                    }
                    // 9.0.23 A_EJECT_ALL: 꽂힌 카트리지를 빼고(뺀 것이 있고 '삽입 후 리셋'이면 마지막에 한 번 리셋), 디스크·카세트, 가상 하드가 없으면 하드 디스크도
                    let mut rs = false;
                    if a == Act::EjectAll {
                        // 9.0.23 A_EJECT_ALL: `for (n = 0; n < 5; n++)` — 슬롯 1~5 칸만 (마스터님 결정 2026-11-28 2-5, 점검 19번). 6~8번 칸은 그대로
                        for n in 0..EJECT_ALL_SLOTS.min(msx::CART_SLOTS) {
                            if app.m.dev.slots.carts[n].is_none() {
                                continue;
                            }
                            sram_save_slot!(n);
                            app.cs.specials.eject(&mut app.m, n);
                            rs |= app.reset.after_cart;
                        }
                        for n in 0..EJECT_ALL_SLOTS.min(msx::CART_SLOTS) {
                            app.cs.sram_rom[n] = ([0u8; io_svc::PATH_MAX], 0);
                            app.cs.sram_special[n] = false;
                        }
                    }
                    let drives: &[usize] = match a {
                        Act::DiskEject(0) => &[0],
                        Act::DiskEject(_) => &[1],
                        _ => &[0, 1],
                    };
                    for &d in drives {
                        if app.m.dev.media.fdc_kind != 0 {
                            let _ = app.m.dev.media.fdc.eject(d);
                        }
                        if d == 0 {
                            len_a = 0;
                        } else {
                            len_b = 0;
                        }
                    }
                    media.set_disk_a(if len_a > 0 {
                        core::str::from_utf8(&app.cs.pick_name[..len_a]).unwrap_or("")
                    } else {
                        ""
                    });
                    media.set_disk_b(if len_b > 0 {
                        core::str::from_utf8(&app.cs.pick_name_b[..len_b]).unwrap_or("")
                    } else {
                        ""
                    });
                    if a == Act::EjectAll {
                        app.m.dev.io.tape.insert(None, 0); // 9.0.23 tape_eject
                        app.cs.tape_name.1 = 0;
                        if !vhd_any!() {
                            // 9.0.23 A_EJECT_ALL: 하드를 뺐고 `hd_reset_eject` 이면 마지막 다시 시작에 더함 (빈 하드는 9.0.23 도 안 봄: `hd_secs` 가 있을 때만)
                            rs |= hd_eject0!() && app.reset.hd_eject;
                        }
                        if rs {
                            msx::reset(&mut app.m);
                        }
                    }
                    app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                    app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                }
                Act::SpecialKind(slot, kind) => {
                    let n = usize::from(slot);
                    // 롬 파일(과 MoonSound 의 큰 웨이브 롬)은 **MSX 와 소리를 돌리면서** 먼저 읽는다 (USB 에서 찾는 데만 0.3 초까지 걸림)
                    let sp_now = msx_core::spcat::by_kind(i32::from(kind));
                    let (mut file_n, mut moon_rom) = (0usize, None);
                    if let Some(sp) = sp_now {
                        let wave = extdev::moon_missing(&app.m, sp);
                        let file = shell::cartctl::reads_rom(sp)
                            || sp.how == msx_core::spcat::SPK_MMEDIA;
                        if (file || wave) && rt_bufs.is_none() {
                            rt_bufs = hal::uefi::alloc_pages(t, msx::ROM_MAX, false)
                                .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                        }
                        if (file || wave)
                            && let Some((rb, sb)) = rt_bufs.as_mut()
                        {
                            let got = app.usb_job(&mut frame_env!(), &mut usbio, |v| {
                                let mut found = 0usize;
                                if file {
                                    for cand in shell::cartctl::rom_candidates(sp) {
                                        let mut pb = PathBuf::new();
                                        pb.push("\\Machines\\").push(cand);
                                        if let Some(k) =
                                            usbmenu::read_path(v, tsc_hz, sb, pb.as_str(), rb)
                                        {
                                            found = k;
                                            break;
                                        }
                                    }
                                }
                                let rom = wave
                                    .then(|| extdev::read_moon(t, v, tsc_hz))
                                    .flatten();
                                (found, rom)
                            });
                            if let Some(got) = got {
                                (file_n, moon_rom) = got;
                            }
                            // 읽는 동안 돌린 프레임은 화면에 안 올렸으므로 다음에 통째로
                            app.disp.scr.invalidate();
                            app.disp.live_dirty = None;
                        }
                    }
                    if let Some(rom) = moon_rom {
                        extdev::set_moon(t, &mut app.m, rom);
                    }
                    sram_save_slot!(n); // 9.0.23 special_apply → cart_remove: 옛 카트리지의 SRAM 먼저 (바뀐 것만 쓰므로 거절돼도 해 없음)
                    let mut vol: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                        Some(s) => Some(s as &mut dyn usbmenu::Vol),
                        None => app
                            .link
                            .fwv
                            .as_deref_mut()
                            .map(|f| f as &mut dyn usbmenu::Vol),
                    };
                    match (
                        sp_now,
                        vol.is_some() || !sp_now.is_some_and(shell::cartctl::needs_rom),
                    ) {
                        (Some(sp), true) => {
                            if rt_bufs.is_none() {
                                rt_bufs = hal::uefi::alloc_pages(t, msx::ROM_MAX, false)
                                    .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                            }
                            let mut rom_n = if shell::cartctl::reads_rom(sp) {
                                file_n
                            } else {
                                0
                            };
                            // 9.0.23 special_apply SPK_VHD·SPK_VHD3: 읽은 Nextor 롬에 X86MSX 드라이버 뱅크를 붙여 만든다 (`vhd_build_rom`) — 못 만들면 "롬을 쓸 수 없음"
                            let mut vhd_bad = false;
                            if matches!(
                                sp.how,
                                msx_core::spcat::SPK_VHD | msx_core::spcat::SPK_VHD3
                            ) && rom_n > 0
                                && let Some((rb, _)) = rt_bufs.as_mut()
                            {
                                match vhdboot::build_in_place(
                                    rb,
                                    rom_n,
                                    if sp.how == msx_core::spcat::SPK_VHD3 {
                                        3
                                    } else {
                                        2
                                    },
                                    ini.nextor_patch.unwrap_or(0),
                                ) {
                                    Some(sz) => rom_n = sz,
                                    None => vhd_bad = true,
                                }
                            }
                            // X86 Multimedia: 부팅 때와 같은 장치를 먼저 달고(처음 한 번), 롬은 파일 또는 내장
                            let mm_img;
                            let mm = sp.how == msx_core::spcat::SPK_MMEDIA;
                            if mm {
                                mm_img = mm_rom_image(
                                    rt_bufs
                                        .as_ref()
                                        .map(|b| &b.0[..file_n])
                                        .filter(|_| file_n > 0),
                                    spec.prof.id,
                                );
                                if app.m.dev.ext.mm.mvs.is_none() {
                                    let _ = mm_attach(t, &mut app.m, &ini);
                                }
                            } else {
                                mm_img = [0xFF; SLOT_A_SPECIAL_ROM];
                            }
                            let rom = if mm {
                                Some(&mm_img[..])
                            } else {
                                rt_bufs
                                    .as_ref()
                                    .map(|b| &b.0[..rom_n])
                                    .filter(|_| rom_n > 0 && !vhd_bad)
                            };
                            match if vhd_bad {
                                Err(shell::cartctl::InsertError::Rejected)
                            } else {
                                extdev::insert(
                                    t,
                                    &mut app.m,
                                    &mut app.cs.specials,
                                    n,
                                    sp,
                                    rom,
                                    vol.as_deref_mut(),
                                    tsc_hz,
                                )
                            } {
                                Ok(ins) => {
                                    // (네트워크 카트리지의 USB 랜 호스트는 시작 때만 붙는다 — 실행 중에 꽂으면 호스트가 없으면 "연결 없음")
                                    // 9.0.23 special_apply: cart_special[n] = sp_code(kind), cart_path[n] = 롬 후보 경로 또는 "" (특수 카트리지의 저장 이름은 롬 이름을 쓰지 않음)
                                    if n < msx::CART_SLOTS {
                                        app.cs.sram_special[n] = true;
                                        app.cs.sram_rom[n].1 = 0;
                                    }
                                    if ins.load_sram
                                        && let Some(sc) = app.misc.sram_ctl.as_mut()
                                        && let Some(v) = vol
                                    {
                                        let _ = sc.load_slot(
                                            &mut app.m,
                                            n,
                                            &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                                            v,
                                            tsc_hz,
                                        ); // 9.0.23 sram_load(n): 그 자리만
                                    }
                                    // X86 Multimedia 의 USB 직접 접근: 부팅 때처럼 USB 호스트를 단다
                                    if mm {
                                        let _ = usb_host_attach(
                                            t,
                                            &mut app.m,
                                            &mut usbio,
                                            &mut app.link.fwv,
                                            tsc_hz,
                                            &mut fw_host_p,
                                            false,
                                        );
                                    }
                                    // 9.0.23 special_apply SPK_IDE: kind == 11 && vhd_any() && vhd_cart() < 0 → 연결해 둔 가상 하드를 IDE 디스크로 (볼륨 메모리는 여기서 잡음)
                                    let sunrise_vhd = i32::from(sp.kind) == vhdboot::SUNRISE_KIND
                                        && (0..msx_core::vhd::VHD_N)
                                            .any(|i| ini.vhd_dir(i).is_some())
                                        && vhdboot::sunrise_mode(&app.m, &app.cs.specials)
                                        && (app.m.dev.media.vhd_vols.is_some()
                                            || vhdboot::make_vols(t)
                                                .map(|v| app.m.dev.media.vhd_vols = Some(v))
                                                .is_some());
                                    // Gfx9000: 화면 그림자 (없어도 그려지지만 매 프레임 전부 그림)
                                    if ins.dev == shell::cartctl::Dev::V9990
                                        && !app.disp.scr.has_v9_shadow()
                                        && let Some(sh) = hal::uefi::alloc_pages(
                                            t,
                                            msx_core::v9990::FB_BYTES,
                                            false,
                                        )
                                    {
                                        sh.fill(0);
                                        app.disp.scr.set_v9_shadow(sh);
                                    }
                                    if ins.dev == shell::cartctl::Dev::Vhd || sunrise_vhd {
                                        // 가상 하드 카트리지: 설정의 폴더(VhdDir1~6)를 마운트 (9.0.23 vhd_mount_all). 폴더가 있으면 USB 호스트를 달아야 하고,
                                        // 하드 이미지(옛 캐시 길)를 쓰는 중이면 못 달아 폴더는 안 올림
                                        vhd_on = true;
                                        if let Some(v) = app.m.dev.media.vhd_vols.as_deref_mut() {
                                            v.lfn = ini.vfat_lfn != Some(false);
                                        }
                                        if (0..msx_core::vhd::VHD_N)
                                            .any(|i| ini.vhd_dir(i).is_some())
                                            && usb_host_attach(
                                                t,
                                                &mut app.m,
                                                &mut usbio,
                                                &mut app.link.fwv,
                                                tsc_hz,
                                                &mut fw_host_p,
                                                false,
                                            )
                                        {
                                            if app.m.dev.vhd_dirty() {
                                                let _ = blocking(
                                                    &mut app.sd.dev,
                                                    &mut app.pace,
                                                    &mut app.perf,
                                                    || app.m.dev.vhd_sync(0),
                                                );
                                            }
                                            app.m.dev.vhd_unmount_all();
                                            let ide =
                                                vhdboot::sunrise_mode(&app.m, &app.cs.specials);
                                            let _ = vhdboot::mount_all_with(
                                                &mut app.m,
                                                &ini,
                                                ide,
                                                &mut |_| {},
                                                &mut |i, e| {
                                                    if e == "full" {
                                                        vn_mask |= 1 << i;
                                                    }
                                                },
                                            );
                                        }
                                    }
                                    if ins.no_rhythm {
                                        app.disp.toast.f(S::MbMakotoNoRhythm, format_args!("")); // 9.0.23 makoto_load_rom (quiet 아님)
                                    } else {
                                        app.disp.toast.f(
                                            S::MbSlotInserted,
                                            format_args!("{}: {}", n + 1, sp.name),
                                        );
                                    }
                                    // 9.0.23 after_cart_insert: forced = n == 1 && !M->expand (확장된 기종의 1-1 칸은 강제 리셋 아님)
                                    if app.menu.slot_back.is_some() || app.menu.hard_back.is_some()
                                    {
                                        // 슬롯 창·하드 디스크 창: 리셋하지 않고 계속 (창의 F5 로 직접)
                                    } else if (n == 1 && !slot_expanded) || app.reset.after_cart {
                                        msx::reset(&mut app.m);
                                    } else {
                                        app.misc.mode = app.misc.mode.with_paused(true); // 9.0.23: 삽입 후 리셋이 꺼져 있으면 멈춘 채 두고 사용자가 실행·리셋
                                    }
                                    app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
                                    app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
                                }
                                Err(e) => {
                                    // 9.0.23 special_apply 의 알림: 같은 카트리지(리셋 안 함)·롬 없음(첫 후보 이름)·MSX2 전용·실행 중 못 꽂음 …
                                    if vhd_bad {
                                        app.disp.toast.f(
                                            S::MbVhdNorom,
                                            format_args!(
                                                "Machines\\{}",
                                                shell::cartctl::rom_candidates(sp)
                                                    .next()
                                                    .unwrap_or("")
                                            ),
                                        );
                                    } else {
                                        let tn =
                                            extdev::fail_text(e, sp, n, &mut app.disp.toast.buf);
                                        app.disp.toast.post(tn);
                                    }
                                }
                            }
                        }
                        (None, _) => app.disp.toast.f(S::MbNotYet, format_args!("")),
                        (_, false) => app.disp.toast.f(S::MbNoUsb, format_args!("")),
                    }
                }
                Act::QuickSave | Act::QuickLoad | Act::StateSave => {
                    // 상태 저장 = `States/stateNNNN.sta` 새 파일, 빠른 저장·불러오기 = `States/quicksave.sta` (9.0.23 `do_state_save`·`do_quick_save`·`do_quick_load`).
                    // 저장소: 넘겨받은 USB 가 있으면 그것, 없으면 펌웨어 볼륨 (9.0.23 은 두 길이 같은 P.create·P.write_file — 대조 점검 27번). 옵트인 없이 쓴다
                    let save = a != Act::QuickLoad;
                    media_now!();
                    let vsel: Option<&mut dyn usbmenu::Vol> = match usbio.as_mut() {
                        Some(s) => Some(s as &mut dyn usbmenu::Vol),
                        None => app
                            .link
                            .fwv
                            .as_deref_mut()
                            .map(|f| f as &mut dyn usbmenu::Vol),
                    };
                    match vsel {
                        None => app.disp.toast.f(S::MbNoUsb, format_args!("")),
                        // 앞의 저장을 아직 쓰는 중: 끝난 뒤에 이어서
                        Some(_) if app.stsave.as_ref().is_some_and(stsave::StSave::busy) => {
                            app.st_queued = Some(a)
                        }
                        Some(st) if save => {
                            // 걸린 하드·플로피 일을 먼저 끝내고(플로피의 바뀐 곳도 USB 에), 상태를 담아 쓰기를 건다 — 결과 글은 쓰기가 끝나면
                            if st_buf.is_none() {
                                st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                                    .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                            }
                            let mut path = Some(shell::stfile::Path::new("quicksave.sta"));
                            blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                                if let Some(s) = st.storage() {
                                    usbmenu::finish_all(
                                        s,
                                        &mut app.m.dev.media.fdc.drv,
                                        app.link.hard.as_mut(),
                                        app.link.disk_sync.as_mut(),
                                        tsc_hz,
                                    );
                                }
                                if a == Act::StateSave {
                                    path = st_buf.as_mut().and_then(|(_, scratch)| {
                                        state_next_path(st, tsc_hz, scratch)
                                    });
                                }
                            });
                            let r = match path {
                                Some(p) => state_save_start(
                                    &mut app.stsave,
                                    t,
                                    st,
                                    tsc_hz,
                                    &mut app.m,
                                    &media,
                                    p.as_str(),
                                ),
                                None => Err(usbmenu::SaveRes::Fs.text()),
                            };
                            if let Err(e) = r {
                                app.disp.toast.two(S::St9SaveFail, format_args!("{e}"));
                            }
                        }
                        Some(_) => app.st_load = Some(shell::stfile::Path::new("quicksave.sta")),
                    }
                }
                Act::Screenshot => {
                    // 깨끗한 화면(알림 띠·메뉴 없이)을 뒤 버퍼에 다시 깔고 PNG 로 (9.0.23 `do_screenshot_ui`)
                    app.disp.scr.invalidate();
                    present_clean!(app.disp.scr, app.disp.back, app.m);
                    app.shot_save(t);
                    app.disp.scr.invalidate();
                }
                Act::AudioRec => app.rec_audio_toggle(t, tsc_hz, &mut usbio),
                Act::VidRec => app.rec_video_toggle(t, tsc_hz, &mut usbio),
                Act::Exit | Act::Reboot => {
                    // 끝낼까요? / PC 를 다시 시작할까요? (9.0.23 `pq_act` 확인 창 = 창 15, `shell::askwin` — 예·아니오)
                    let reboot = a == Act::Reboot;
                    let yes = app.exit_ask(&mut live_loc!(), reboot);
                    f0 = hal::time::tsc();
                    if yes {
                        app.exit_silence(&mut usbio); // 9.0.23 `A_EXIT_NOW`: 먼저 `silence_all`
                        if app.audio.midi_out.rec_pending() {
                            midi_rec_save!(); // .mid 녹음기에 남은 것도 (9.0.23: 끝낼 때)
                        }
                        reboot_after = reboot; // 9.0.23 `A_REBOOT_NOW`: 끝낼 때와 같은 정리를 한 뒤 PC 를 다시 시작
                        app.misc.mode = Mode::Quit; // 바퀴 맨 앞이 이 값을 보고 고리를 나감
                        continue;
                    }
                }
                Act::PanaFront => {
                    // 9.0.23 `fw_toggle`: 앞면(펌웨어) 스위치 — 속성의 펌웨어 스위치와 같은 값. turbo R 의 펌웨어 롬은 다음 시작부터
                    let on = app.cur.fw_switch != Some(true);
                    app.cur.fw_switch = Some(on);
                    msx::set_mat_switch(&mut app.m, on);
                }
                // 언어 · 글꼴 창 (옵션 > 언어, RCtrl+RShift+L — 9.0.23 `A_LANG_WIN`·`A_LANG_MENU`)
                Act::LangWin | Act::LangMenu => {
                    if st_buf.is_none() {
                        st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    if let Some((_, scratch)) = st_buf.as_mut() {
                        app.lang_window(&mut live_loc!(), &mut font_cache, &mut scratch[..]);
                        f0 = hal::time::tsc();
                        app.tool_vol_closed(); // 메뉴에서 열었으면 그 메뉴로
                    } else {
                        app.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                }
                // 기종 고르기 (F10 실행 > 기종, 9.0.23 `open_machines`)
                Act::MachineSel | Act::MachineStep(_) => {
                    if mach_store.is_none() {
                        mach_store =
                            filled_slice(t, shell::machwin::MAX, shell::machwin::Entry::EMPTY);
                    }
                    if st_buf.is_none() {
                        st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    if let (Some(store), Some((_, scratch))) =
                        (mach_store.as_deref_mut(), st_buf.as_mut())
                    {
                        let picked = match a {
                            Act::MachineStep(dir) => app.machine_step(
                                &mut live_loc!(),
                                store,
                                &mut scratch[..],
                                name,
                                dir,
                            ),
                            _ => {
                                app.machine_window(&mut live_loc!(), store, &mut scratch[..], name)
                            }
                        }
                        .and_then(|n| static_str(t, n));
                        f0 = hal::time::tsc();
                        if let Some(n) = picked {
                            app.exit_silence(&mut usbio);
                            if app.audio.midi_out.rec_pending() {
                                midi_rec_save!();
                            }
                            switch_to = Some(n);
                            app.misc.mode = Mode::Quit;
                            continue;
                        } else if a == Act::MachineSel {
                            app.tool_vol_closed(); // 고르지 않고 닫음: 메뉴에서 열었으면 그 메뉴로
                        }
                    } else {
                        app.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                }
                // ---- 도구 창 (UI-2): 파일 관리자·이미지 만들기·USB 안전 제거·USB 전체 용량 (shell::fileman·imgmake·usbtools, 길은 toolhost.rs)
                // 9.0.23 A_PRN_VIEW: 인쇄 중(저장 전)이면 그것, 아니면 마지막으로 저장한 용지, 둘 다 없으면 알림
                Act::PrnView
                    if !(app.prn.mode != 0 && app.prn.len > 0) && app.prn.pv_last_len == 0 =>
                {
                    app.disp.toast.s(tr(S::PrnNone))
                }
                Act::DiskCopy
                | Act::ImageMake
                | Act::UsbEject
                | Act::UsbGrow
                | Act::PrnView
                | Act::MachineEdit
                | Act::GameDb => {
                    if st_buf.is_none() {
                        st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    let mut rescan = false;
                    let mut run = shell::toolwin::Txt::<96>::new();
                    // USB 늘리기는 파일을 통째로 옮기므로, 아직 안 쓴 설정을 먼저 쓴다 (성공하면 이후 쓰기가 막힘)
                    if a == Act::UsbGrow
                        && usbio.is_none()
                        && let Some(Some(r)) = app.blocking(|x| x.save_cur(&mut save_env!(), None))
                    {
                        r.report(shell::wnote::What::Settings, settings::PATH);
                    }
                    if let Some((stage, scratch)) = st_buf.as_mut() {
                        rescan = app.tool_vol_open(
                            &mut live_loc!(),
                            stage,
                            scratch,
                            a,
                            name,
                            shell::gamedb::tier(&spec.prof),
                            spec.prof.key_layout.eq_ignore_ascii_case("korean"),
                            &mut run,
                        );
                        f0 = hal::time::tsc();
                        app.tool_vol_closed();
                    } else {
                        app.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                    if rescan {
                        app.usb_rescan(t, pre_ps2.is_some_and(|p| p.present));
                    }
                    // USB 늘리기를 마치고 Enter: 끝낼 때와 같은 정리(쓰기는 이미 막힘) 뒤 PC 를 다시 시작
                    if core::mem::take(&mut app.grow_reboot) {
                        app.exit_silence(&mut usbio);
                        reboot_after = true;
                        app.misc.mode = Mode::Quit;
                        continue;
                    }
                    // 머신 설정 편집기의 "실행": 기종 고르기와 같은 길로 그 머신으로 다시 시작
                    let picked = if run.is_empty() {
                        None
                    } else {
                        static_str(t, run.as_str())
                    };
                    if let Some(n) = picked {
                        app.exit_silence(&mut usbio);
                        if app.audio.midi_out.rec_pending() {
                            midi_rec_save!();
                        }
                        switch_to = Some(n);
                        app.misc.mode = Mode::Quit;
                        continue;
                    }
                }
                // ---- 프린터 (UI-2, 9.0.23 `fe_prn.inc`): 출력 방식 · 인쇄 끝내기 · 용지 찢기 / BASIC 프로그램을 글로 저장 (`fe_basic.inc`)
                Act::PrnOff | Act::PrnText | Act::PrnRaw => {
                    let new = match a {
                        Act::PrnOff => 0,
                        Act::PrnText => 1,
                        _ => 2,
                    };
                    if new != app.prn.mode {
                        // 방식이 바뀌면 지금까지 인쇄한 것을 먼저 저장한다 (9.0.23 `prn_set_mode` → `prn_flush`)
                        if let Some(t) = prn_flush!() {
                            app.disp.toast.s(t.as_str());
                        }
                        app.prn.mode = new;
                        msx::set_printer(&mut app.m, new != 0);
                    }
                    app.disp.toast.s(match new {
                        0 => tr(S::PrnOff),
                        1 => tr(S::PrnText),
                        _ => tr(S::PrnRawOn),
                    });
                }
                Act::PrnEnd | Act::PrnTear => match prn_flush!() {
                    Some(t) => {
                        let ok = !t.as_str().starts_with(tr(S::PrnFail));
                        if a == Act::PrnTear && ok {
                            app.prn.pv_last_len = 0; // 9.0.23 A_PRN_TEAR: pv_valid = 0, prn.pv_last_len = 0
                            app.disp.toast.s(tr(S::PrnTorn));
                        } else {
                            app.disp.toast.s(t.as_str());
                            // 9.0.23 prn_flush(1): 미리보기 팝업이 켜져 있으면(PrnPreview 1·2) 인쇄 끝내기 뒤에 방금 저장한 용지를 띄움
                            if a == Act::PrnEnd && ok && app.prn.preview != 0 {
                                pending_act = Some(Act::PrnView);
                            }
                        }
                    }
                    None => {
                        // 9.0.23: 인쇄한 것이 없으면 방금 저장한 파일 이름(있으면)을 알림 — 이 판은 이름을 따로 기억하지 않아 "인쇄한 것 없음"
                        app.disp.toast.s(tr(S::PrnNone));
                    }
                },
                // 인쇄 뒤 미리보기 팝업 방식 (9.0.23 A_PRN_POP0~2: prn.preview = 0~2, settings_changed)
                Act::PrnPop(i) => {
                    app.prn.preview = i.min(2);
                    app.cur.prn_preview = Some(app.prn.preview);
                }
                // 테이프 위치 (9.0.23 do_action A_TAPE_POS + n: 테이프 안 n 번째 파일 머리로 옮김)
                Act::TapePos(i) => {
                    let mut f =
                        [msx_core::tape::TapeFile::default(); msx_core::tape::TAPE_FILES_MAX];
                    let n = app.m.dev.io.tape.scan(&mut f);
                    if app.m.dev.io.tape.loaded() && usize::from(i) < n {
                        app.m.dev.io.tape.seek(f[usize::from(i)].pos as usize);
                    }
                }
                Act::BasConv => {
                    if st_buf.is_none() {
                        st_buf = hal::uefi::alloc_pages(t, io_boot::STAGE, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    if let Some((stage, scratch)) = st_buf.as_mut() {
                        // 메모리의 BASIC 프로그램(TXTTAB F676h)을 LIST 모양 글로 바꿔 USB 의 BASIC\BASIC_####.txt 에 쓴다
                        let conv = {
                            let (_, mut bus) = app.m.split();
                            msx_core::basictxt::detok(
                                &mut |ad| msx_core::z80::Bus::read(&mut bus, ad),
                                &mut stage[..1 << 20],
                            )
                        };
                        match conv {
                            Ok((n, _lines)) if n > 0 => {
                                let res =
                                    blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                                        with_tool_host(
                                            vol_of(&mut usbio, &mut app.link.fwv),
                                            tsc_hz,
                                            &mut scratch[..],
                                            media_in_use(
                                                &app.link.hard,
                                                &app.link.disk_sync,
                                                len_a,
                                                len_b,
                                            ),
                                            &mut app.link.usb_ejected,
                                            |bh| shell::prnwin::save_basic(bh, &stage[..n]),
                                        )
                                    });
                                let t =
                                    shell::prnwin::result_text(S::BasSaved, S::BasSavefail, &res);
                                app.disp.toast.s(t.as_str());
                            }
                            Err(msx_core::basictxt::BasError::NoRoom) => {
                                app.disp.toast.s(tr(S::BasSavefail))
                            }
                            _ => app.disp.toast.s(tr(S::BasNoprog)),
                        }
                    } else {
                        app.disp.toast.f(S::NoMemory, format_args!(""));
                    }
                }
                Act::Recent(k, i) => {
                    // 최근 파일 (9.0.23 `recent_open`): 같은 고르기 창이 그 파일을 고른 것처럼 넣는다 (카트리지 칸·드라이브 A/B·카세트)
                    let kind = shell::recent::kind_of_menu(k);
                    if app.cur.recent.get(kind, usize::from(i)).is_some() {
                        app.want.recent = Some((k, i));
                        match kind {
                            0 => app.want.cart = Some(shell::recent::cart_of_menu(k)),
                            1 => app.want.disk = Some(u8::from(k == 5)),
                            _ => (app.want.media, app.want.tape) = (true, kind == 2),
                        }
                    }
                }
                Act::Stereo => {
                    // 9.0.23 `A_STEREO`: 스테레오 ↔ 모노 (믹서 팬을 기계에 넣을지)
                    app.audio.mixer.stereo = !app.audio.mixer.stereo;
                    apply_mix(&mut app.m.dev, &app.audio.mixer);
                    app.disp.toast.f(
                        if app.audio.mixer.stereo {
                            S::PrStereoOn
                        } else {
                            S::PrMono
                        },
                        format_args!(""),
                    );
                }
                Act::SprToggle => {
                    // 9.0.23 `A_SPR_TOGGLE`: 스프라이트 보이기 켬/끔 (`SpriteHide`)
                    app.m.dev.video.vdp.spr_hide = !app.m.dev.video.vdp.spr_hide;
                    let mut tmp = [0u8; 96];
                    let mut w = Cursor { b: &mut tmp, n: 0 };
                    let _ = write!(
                        w,
                        "{}: {}",
                        tr(S::PrSprShow),
                        if app.m.dev.video.vdp.spr_hide {
                            "OFF"
                        } else {
                            "ON"
                        }
                    );
                    let k = w.n;
                    app.disp
                        .toast
                        .s(core::str::from_utf8(&tmp[..k]).unwrap_or(""));
                }
                // ---- 네트워크 창 (3차 C, 9.0.23 `fe_net.inc` 유선 부분): 상태·주소 설정·다시 연결·핑·인터넷 시간. 무선은 드라이버가 없어 아직
                // 무선 네트워크 창 (3차 W1, `fe_net.inc` 무선 부분): 찾은 공유기 → 고르기 → 암호 → 연결. 접속하면 공유기·암호를 설정에 저장
                Act::NetWifi => {
                    let (changed, sw_req) = app.net_wifi_open(
                        &mut live_loc!(),
                        &mut net_side,
                        wifi_off,
                        &mut ntp,
                        net_drv,
                        &mut wifi_cards,
                        wifi_pc,
                    );
                    app.net_wifi_closed(sw_req, net_drv, &mut set_check_at, &mut pending_act);
                    f0 = hal::time::tsc();
                    if changed || sw_req.is_some() {
                        ntp.store(&mut app.cur);
                        app.net_settings_save(tsc_hz, &mut usbio, &mut pers, &mut set_check_at, &mut set_toast);
                    }
                }
                Act::NetWired => {
                    let (changed, cfg, sw_req) =
                        app.net_wired_open(&mut live_loc!(), &mut net_side, &mut ntp, net_drv);
                    app.net_wired_closed(sw_req, net_drv, &mut set_check_at, &mut pending_act);
                    f0 = hal::time::tsc();
                    if changed || sw_req.is_some() {
                        // 바뀐 네트워크·시간 설정을 설정 파일에 (9.0.23 Esc 닫기(저장))
                        cfg.store(&mut app.cur);
                        ntp.store(&mut app.cur);
                        app.net_settings_save(tsc_hz, &mut usbio, &mut pers, &mut set_check_at, &mut set_toast);
                    }
                }
                Act::None | Act::Menu => {}
                // 아직 없는 동작(9.0.23 `A_NOT_YET`): 메뉴에는 보이고 고르면 알림. 구현이 생기면 위에 한 줄 보탬.
                _ => app.disp.toast.f(S::MbNotYet, format_args!("")),
            }
        }
        // 가상 하드 용량 부족 안내 창 (9.0.23 `vhd_notice_tick`·`vn_apply`·`vn_open_settings`): 알릴 칸이 있고 다른 창이 없으면 한 칸씩. 그새 연결됐거나 연결을 끊은 칸은 건너뜀.
        // 9.0.23 처럼 마지막 실패 1 초 뒤에 연다 (`vn_due`)
        if vn_mask & !vn_due.0 != 0 {
            vn_due.1 = hal::time::tsc() + tsc_hz;
        }
        vn_due.0 = vn_mask;
        let mut vhd_form_req: Option<(u8, u32)> = None; // [설정 열기]: (드라이브, 미리 채울 용량)
        if vn_mask != 0
            && hal::time::tsc() >= vn_due.1
            && !app.want.media
            && app.want.cart.is_none()
            && app.want.disk.is_none()
            && usbio.is_some()
            && let Some(i) = (0..msx_core::vhd::VHD_N).find(|&i| vn_mask & (1 << i) != 0)
        {
            {
                vn_mask &= !(1 << i);
                if app.m.dev.vhd_geometry(i).is_none()
                    && let Some(dir) = ini.vhd_dir(i)
                {
                    vn_shown |= 1 << i;
                    let (have, ck) = ini.vhd_size[i];
                    let notice = shell::vhdform::Notice::new(
                        i as u8,
                        app.m.dev.vhd_need_mb(i),
                        u32::from(have),
                        i32::from(ck),
                        app.m.dev.vhd_vol_kind(i),
                        dir,
                    );
                    let (ev, notice) = vhd_notice_window!(notice);
                    f0 = hal::time::tsc();
                    if let Some(req) =
                        app.vhd_notice_finish(&mut vhd_loc!(), t, tsc_hz, i, ev, &notice)
                    {
                        vhd_form_req = Some(req);
                    }
                }
            }
        }
        if (app.want.cart.is_some()
            || app.want.media
            || (app.want.disk.is_some() && app.m.dev.media.fdc_kind != 0))
            && (usbio.is_some() || app.link.fwv.is_some())
        {
            // F9 = 실행 중 디스크 이미지 바꾸기: 밀린 저장을 끝내고, USB 메뉴를 다시 띄워(§8-25: 그동안 기계·소리는 계속 돎) 고른 이미지를 넣는다.
            // 메뉴에서 디스크 위 Enter = 드라이브 A, B 키 = 드라이브 B. Esc 면 그대로. 창이 떠 있는 동안 키는 창만 받는다.
            // 하드디스크 캐시의 걸린 읽기·쓰기와 플로피 저장도 모두 끝낸다(메뉴가 같은 완료 큐·꼬리표를 쓰므로)
            app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
            app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
            if let Some(st) = usbio.as_mut() {
                blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                    usbmenu::finish_all(
                        st,
                        &mut app.m.dev.media.fdc.drv,
                        app.link.hard.as_mut(),
                        app.link.disk_sync.as_mut(),
                        tsc_hz,
                    )
                });
            }
            let usb_ok = usbio.is_some(); // 아래 하드 넣기(자동 카트리지 꽂기)가 `st` 를 쥔 채로 묻지 않도록 미리
            // 메뉴가 쓸 저장소: 넘겨받은 USB 가 있으면 그것, 없으면 펌웨어 볼륨(`UsbIo=0`)
            // (펌웨어 볼륨은 `tick` 이 `app` 전체를 빌리는 동안 `App` 밖에 두었다가 `pick` 뒤에 돌려놓는다)
            let mut fwv_out = app.link.fwv.take();
            let st: &mut dyn usbmenu::Vol = match usbio.as_mut() {
                Some(s) => s,
                None => match fwv_out.as_deref_mut() {
                    Some(f) => f,
                    None => {
                        app.link.fwv = fwv_out;
                        continue;
                    }
                },
            };
            // F10 목록 상자가 뒤 버퍼에 남아 있을 수 있으니 MSX 화면을 다시 그려 올림
            app.disp.scr.invalidate();
            present_clean!(app.disp.scr, app.disp.back, app.m);
            app.disp.blit_all(t);
            app.disp.live_dirty = None;
            app.disp.live_redraw = false;
            let (mut nex, mut nname) = (usbmenu::Extra::default(), [0u8; io_svc::PATH_MAX]);
            nex.vhd_slot = app.want.vhd;
            // 어느 파일 고르기 창인가 (9.0.23 `open_browser(slot)`)
            use shell::browse::Kind as Br;
            nex.kind = if let Some(d) = app.want.vhd {
                Br::Vhd(d)
            } else if let Some(n) = app.want.cart {
                Br::Rom(n)
            } else if let Some(d) = app.want.disk {
                Br::Disk(d)
            } else if app.want.tape {
                Br::Tape
            } else if app.want.midi_file.is_some() {
                Br::Mid
            } else {
                Br::Hard(app.want.hd2)
            };
            if app.want.midi_file.is_some() {
                // 연주 목록·지금 곡 자리 (한 번 잡아 계속 씀). 고르기 창이 목록을 빌려 가 왼쪽 칸에 보인다
                if app.midi.list.is_none()
                    && let Some(b) = hal::uefi::alloc_pages(t, MIDI_FILE_MAX, false)
                {
                    app.midi.list = Some(shell::midilist::Playlist::new(b));
                }
                if app.midi.play_buf.is_none() {
                    app.midi.play_buf = hal::uefi::alloc_pages(t, MIDI_FILE_MAX, false);
                }
                nex.mid_list = app.midi.list.take();
                nex.mid_playing = app.midi.play.as_ref().and_then(|p| p.idx);
            }
            if let Some((di, mb)) = vhd_form_req.take() {
                // 용량 부족 안내 창의 [설정 열기]: 그 폴더의 설정 창을 권장 용량으로 채워 연다 (9.0.23 `vn_open_settings`)
                let mut pb = [0u8; io_svc::PATH_MAX];
                if let Some(d) = ini.vhd_dir(usize::from(di))
                    && let Some((vol, n)) = shell::menu::vol_path_of_dir(d, &mut pb)
                {
                    nex.vhd_open = Some(usbmenu::VhdOpen {
                        vol,
                        path: pb,
                        len: n,
                        mb,
                        kind: i32::from(ini.vhd_size[usize::from(di)].1),
                    });
                }
            }
            nex.ask = app.want.cart.is_some(); // 카트리지 롬이 DB 에 없으면 종류를 묻는다 (9.0.23 `cart_ask_ok`)
            nex.dbs = rt_dbs; // 이미 읽어 둔 롬 DB 를 쓰고, 묻느라 새로 읽었거나 기억을 더했으면 아래에서 받는다
            let mut vhd_remount = false; // Nextor 롬 파일을 가상 하드 카트리지로 꽂았음 — 설정 폴더 마운트는 `st` 를 놓은 뒤
            if let Some((k, i)) = app.want.recent.take() {
                // 최근 파일: 그 파일에 대고 누를 키 (카트리지·드라이브 A = Enter, 드라이브 B = B, 카세트 = T)
                let kind = shell::recent::kind_of_menu(k);
                if let Some((p, _)) = app.cur.recent.get(kind, usize::from(i)) {
                    let n = p.len().min(io_svc::PATH_MAX);
                    nex.path_auto[..n].copy_from_slice(&p.as_bytes()[..n]);
                    nex.auto = Some((n, shell::menu::K_ENTER)); // 드라이브·카세트는 창 종류(`nex.kind`)가 정함
                }
            }
            // 창이 뜬 동안 기계를 돌리는 부름: 넘겨받은 USB 와 뒤 버퍼는 창이 쥐고 있어 인자로 받는다
            // 뒤 버퍼도 창이 쥐는 동안 `App` 밖으로 빼 둔다 (`tick` 이 `app` 전체를 빌리므로) — 끝나면 돌려놓음
            let gop = app.disp.gop;
            // 단축키를 탐색기보다 먼저 (9.0.23 `key_event`): 받으면 탐색기를 닫고 그 일, 끝나면 이 탐색기로 (`pick_own` = 이 탐색기를 연 동작)
            app.menu.corner = (0, false); // 탐색기가 닫힌 뒤 포인터가 구석에 있어도 바로 메뉴가 열리지 않게
            nex.hot = usbmenu::PickHot {
                keys: Some(shell::keys::HotKeys::new(
                    app.hid.kb.shortcuts,
                    shell::keys::HotMode::All,
                )),
                act: None,
            };
            let pick_own = if let Some(n) = app.want.cart {
                Some(Act::CartInsert(n))
            } else if let Some(d) = app.want.disk {
                Some(Act::DiskInsert(d))
            } else if app.want.tape {
                Some(Act::TapeInsert)
            } else if app.want.midi_file.is_some() {
                Some(Act::MidiFront) // MIDI 파일 고르기: 전면창 단축키(F9)면 Esc 처럼 닫고 전면창으로
            } else if app.want.vhd.is_none() && app.want.media {
                Some(Act::HdInsert(u8::from(app.want.hd2)))
            } else {
                None
            };
            let back = core::mem::take(&mut app.disp.back);
            let pointer = core::cell::Cell::new(None); // 창 위 마우스: 프레임을 돌린 뒤 읽어 창에 건넴
            let refresh = core::cell::Cell::new(false); // 팝업 뒤의 MSX 화면을 통째로 다시
            // 슬롯 창에서 넘어왔으면 그 창을 뒤에 남겨 둔다
            let behind = if let Some((n, _)) = app.menu.slot_back {
                let mut w = app.slot_win();
                w.focus(n, false);
                w.behind = true;
                Some(core::cell::RefCell::new(usbmenu::BehindWin::Slot(w)))
            } else if let Some((d, _)) = app.menu.disk_back {
                Some(core::cell::RefCell::new(usbmenu::BehindWin::Disk(
                    app.disk_win_back((len_a, len_b), d),
                )))
            } else if let Some((n, _)) = app.menu.hard_back {
                let st = app.hard_state(media.hard(), hd2_cur.as_str(), &ini, disk_write);
                let mut w = shell::hardwin::HardWin::new(&st);
                w.focus(n, false);
                w.behind = true;
                Some(core::cell::RefCell::new(usbmenu::BehindWin::Hard(w)))
            } else if app.menu.tape_back.is_some() {
                let mut w = shell::tapewin::TapeWin::new(&app.tape_state());
                w.behind = true;
                Some(core::cell::RefCell::new(usbmenu::BehindWin::Tape(w)))
            } else if app.want.midi_file.is_some()
                && let Some((w, sc)) = app.midi.front_keep.take()
            {
                // MIDI 전면창에서 왔으면 전면창을 뒤에 그대로 (마스터님 2026-12-12: 고르기 창이 뜰 때 전면창이 사라지면 안 됨)
                Some(core::cell::RefCell::new(usbmenu::BehindWin::Front(w, sc)))
            } else {
                None
            };
            let mut ui = usbmenu::Ui {
                gop: &gop,
                mn: app.disp.mn,
                back: &mut back[..],
                direct: app.disp.direct,
                ptr: Some(&pointer),
                refresh: Some(&refresh),
                behind: behind.as_ref(),
            };
            let mut tick =
                |st: &mut dyn usbmenu::Vol, ub: &mut [u32]| -> Option<(u32, u32, u32, u32)> {
                    if let Some(a) = usbmenu::take_vol() {
                        app.vol_act(a); // 창을 둔 채 음량·무음 (9.0.23 도 창은 그대로)
                    }
                    if app.frame_due() {
                        if refresh.take() {
                            app.disp.scr.invalidate();
                        }
                        app.live_tick(&mut frame_env!(), st.storage(), Some(ub));
                        usbmenu::frame_done(); // 창의 느린 일은 이 바로 뒤에만
                        if let Some(mut p) = app.win_ptr() {
                            // 창이 파일 답을 기다리는 동안에는 여러 프레임이 지나도 안 꺼내 간다: 앞의 누름·휠을 잃지 않게 합친다
                            if let Some(o) = pointer.take() {
                                (p.press, p.wheel, p.moved) =
                                    (p.press | o.press, p.wheel + o.wheel, p.moved || o.moved);
                            }
                            pointer.set(Some(p));
                        }
                        app.disp.live_dirty.take()
                    } else {
                        let dt = win_rest(t, app.pace.target, tsc_hz);
                        app.rested(dt);
                        None
                    }
                };
            bootlog::rec_soft(format_args!("file picker open"));
            let picked = usbmenu::pick(
                t,
                &mut ui,
                st,
                tsc_hz,
                cart_buf,
                &mut nname,
                &mut nex,
                &mut pers,
                Some(&mut tick),
            );
            bootlog::rec_soft(format_args!("file picker closed"));
            {
                let (what, len, size) = match &picked {
                    Some(usbmenu::Pick::Cart { path_len, size, .. }) => {
                        ("cartridge", *path_len, *size)
                    }
                    Some(usbmenu::Pick::Disk { path_len, size, .. }) => ("disk", *path_len, *size),
                    Some(usbmenu::Pick::Hard) => ("hard disk", 0, 0),
                    None => ("nothing", 0, 0),
                };
                bootlog::diag_note(format_args!(
                    "picked: {what} {size} bytes \"{}\"",
                    core::str::from_utf8(&nname[..len.min(nname.len())]).unwrap_or("?")
                ));
            }
            app.disp.back = back;
            if let Some(usbmenu::BehindWin::Front(w, sc)) = behind.map(core::cell::RefCell::into_inner) {
                app.midi.front_keep = Some((w, sc)); // 뒤에 두었던 전면창을 돌려받아 다시 열 때 그대로
            }
            // MIDI 파일 고르기: 빌려 준 연주 목록을 돌려받고 (빠진 곡에 맞춰 지금 곡 번호도), 왼쪽에서 곡을 골랐으면 그 곡부터 그 기기로 (전면창으로 돌아감 — `front_back`)
            if let Some(l) = nex.mid_list.take() {
                app.midi.list = Some(l);
                if let Some(p) = app.midi.play.as_mut() {
                    p.idx = nex.mid_playing;
                }
            }
            if let (Some(dev), Some(i)) = (app.want.midi_file, nex.mid_start.take()) {
                app.file_play_start(dev, i);
            }
            app.disp.scr.invalidate(); // 팝업 창 자리를 MSX 화면으로 되돌림
            nex.hot.keys = None;
            if let Some(h) = nex.hot.act.take() {
                // 탐색기가 단축키를 받음: 이 탐색기를 연 단축키면 Esc 처럼 닫기만, 아니면 다음 프레임에 그 일 → 끝나면 이 탐색기로
                // (F10 = 모두 닫고 메뉴, 슬롯 창에서 열었으면 돌아갈 곳은 슬롯 창)
                nex.cancelled = Some(h) == pick_own;
                if Some(h) != pick_own {
                    app.menu.hot = Some(h);
                    let back = app.menu.snap.take();
                    // 전면창의 파일 고르기에서 다른 창으로: 전면창은 놓고 잠깐 고른 음원을 되돌림 (2026-12-28: 설정 파일에 나갈 수 있었음)
                    let left_front = app.midi.reopen && h != Act::MidiFront;
                    if left_front {
                        app.front_abandon(t);
                        app.menu.front_back = false;
                    }
                    (app.menu.ret, app.menu.ret_snap) = if h == Act::Menu
                        || left_front
                        || app.menu.slot_back.is_some()
                        || app.menu.disk_back.is_some()
                        || app.menu.hard_back.is_some()
                        || app.menu.tape_back.is_some()
                    {
                        (None, None)
                    } else {
                        (pick_own, back)
                    };
                }
            }
            if nex.cancelled && app.menu.snap.is_some() {
                app.tool_vol_closed(); // Esc: 선택창을 연 메뉴로 (슬롯 창에서 열었으면 `slot_back` 이 슬롯 창으로)
            }
            app.link.fwv = fwv_out;
            // 탐색기에서 연 게임: DB 에 없으면 `st` 를 놓은 뒤 더한다 (롬 슬롯 번호, 디스크 A 의 내용 SHA-1)
            let (mut new_cart, mut new_disk) = (None::<usize>, None::<msx_core::romdb::Hex>);
            let st: &mut dyn usbmenu::Vol = match usbio.as_mut() {
                Some(s) => s,
                None => match app.link.fwv.as_deref_mut() {
                    Some(f) => f,
                    None => continue,
                },
            };
            match picked {
                Some(usbmenu::Pick::Disk {
                    path_len,
                    size,
                    buf,
                }) if app.m.dev.media.fdc_kind != 0 && app.want.vhd.is_none() && !app.want.hd2 => {
                    new_disk = buf.get(..size).map(msx_core::romdb::sha1_hex);
                    app.m.dev.media.fdc.insert(
                        0,
                        buf,
                        !disk_write
                            || core::str::from_utf8(&nname[..path_len])
                                .is_ok_and(usbmenu::read_only_path),
                    );
                    app.cs.pick_name[..path_len].copy_from_slice(&nname[..path_len]);
                    len_a = path_len;
                    swapped = Some((size, 0));
                    app.cur.recent.add(
                        1,
                        core::str::from_utf8(&nname[..path_len]).unwrap_or(""),
                        "",
                    ); // 최근 파일
                }
                // 9.0.23 cart_insert_file(fe.c:4966): 묶음 파일이 아니고, 그 슬롯에 특수 카트리지가 아닌 롬이 있고 경로가 같으면 다시 꽂지도 리셋하지도 않고 알림만
                // (이 판은 종류를 직접 고르는 길이 없어 '종류 지정이 같음'은 늘 참)
                Some(usbmenu::Pick::Cart {
                    path_len, forced, ..
                }) if app.want.cart.is_some_and(|n| {
                    let n = usize::from(n);
                    // 9.0.23 fe.c:4967: 종류 지정이 같을 때만 (`!xe->user_type || cart_mapper[n] == xe->type`)
                    n < msx::CART_SLOTS
                        && app.m.dev.slots.carts[n].is_some()
                        && !app.cs.sram_special[n]
                        && shell::cartctl::same_rom_path(
                            &app.cs.sram_rom[n].0[..app.cs.sram_rom[n].1],
                            &nname[..path_len],
                        )
                        && forced.is_none_or(|f| {
                            app.m.dev.slots.carts[n]
                                .as_ref()
                                .is_some_and(|c| c.mapper == f)
                        })
                }) =>
                {
                    let cpath = core::str::from_utf8(&nname[..path_len]).unwrap_or("?");
                    let mut tmp = [0u8; 160];
                    let mut w = Cursor { b: &mut tmp, n: 0 };
                    let _ = write!(
                        w,
                        "{}: {}",
                        tr(S::MbSameCart),
                        cpath.rsplit(['/', '\\']).next().unwrap_or(cpath)
                    );
                    let k = w.n;
                    app.disp
                        .toast
                        .s(core::str::from_utf8(&tmp[..k]).unwrap_or(""));
                }
                Some(usbmenu::Pick::Cart {
                    path_len,
                    size,
                    forced,
                }) if app.want.cart.is_some() => {
                    // 실행 중 카트리지 넣기 (9.0.23 `cart_insert_file`): 서명·ROM DB(`Databases\`)로 종류를 정해 고른 슬롯에 꽂는다 (`shell::cartctl::insert_rom`)
                    let n = usize::from(app.want.cart.unwrap_or(0));
                    let cpath = core::str::from_utf8(&nname[..path_len]).unwrap_or("?");
                    rt_dbs = nex.dbs.or(rt_dbs);
                    if rt_dbs.is_none() {
                        rt_dbs = Some(cartio::load_dbs(t, st, tsc_hz));
                    }
                    let ldb = rt_dbs.unwrap_or_default();
                    if let Some(sc) = app.misc.sram_ctl.as_mut() {
                        let _ = sc.save_cart(
                            &mut app.m,
                            n,
                            tsc_hz,
                            &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                            st,
                        ); // 9.0.23 cart_insert_file → cart_remove: 옛 카트리지의 SRAM 먼저
                    }
                    // 9.0.23 cart_insert_file(fe.c:4983): Nextor 롬이면 X86MSX 가상 하드로 — 드라이버 뱅크를 붙여 `Mapper::Vhd` 로 꽂고(DB 는 안 봄), 다른 슬롯의 가상 하드 카트리지는 뺌, 꽂은 뒤 폴더 마운트
                    let mut size = size;
                    let nextor = msx_core::vhd::is_nextor_rom(&cart_buf[..size]);
                    let mut nextor_bad = false;
                    if nextor {
                        match vhdboot::build_in_place(
                            cart_buf,
                            size,
                            2,
                            ini.nextor_patch.unwrap_or(0),
                        ) {
                            Some(sz) => size = sz,
                            None => nextor_bad = true,
                        }
                        if !nextor_bad && app.m.dev.media.vhd_vols.is_none() {
                            match vhdboot::make_vols(t) {
                                Some(v) => app.m.dev.media.vhd_vols = Some(v),
                                None => nextor_bad = true,
                            }
                        }
                        if !nextor_bad {
                            for k in (0..msx::CART_SLOTS).filter(|&k| k != n) {
                                if app.m.dev.slots.carts[k]
                                    .as_ref()
                                    .is_some_and(|c| c.mapper == Mapper::Vhd)
                                {
                                    app.cs.specials.eject(&mut app.m, k);
                                    app.cs.sram_special[k] = false;
                                    app.cs.sram_rom[k].1 = 0;
                                }
                            }
                            app.m.dev.media.vhd.v3 = false;
                        }
                    }
                    let inserted = if nextor_bad {
                        Err(shell::cartctl::InsertError::Rejected)
                    } else {
                        app.cs.specials.insert_rom(
                            &mut app.m,
                            n,
                            &ldb.dbs(),
                            ldb.usr,
                            cpath,
                            &cart_buf[..size],
                            nextor.then_some(Mapper::Vhd).or(forced),
                        )
                    };
                    match inserted {
                        Ok(ch) => {
                            if nextor {
                                vhd_on = true;
                                vhd_remount = true; // 폴더 마운트는 아래(`st` 를 놓은 뒤)에서
                                if let Some(v) = app.m.dev.media.vhd_vols.as_deref_mut() {
                                    v.lfn = ini.vfat_lfn != Some(false);
                                }
                            }
                            // 9.0.23 cart_insert_file: cart_path[n] = path, cart_special[n] = 0 (슬롯 2·확장 슬롯도) 뒤 sram_load(n).
                            // 디스크 롬을 디스크 인터페이스로 꽂았으면(fe.c:4999) cart_special[n] = 64·65 이고 sram_load·recent_add·확장 슬롯 안내 없이 after_cart_insert 만
                            let disk_if = ch.disk_if.is_some();
                            if n < msx::CART_SLOTS {
                                let k = path_len.min(io_svc::PATH_MAX);
                                app.cs.sram_rom[n].0[..k].copy_from_slice(&nname[..k]);
                                app.cs.sram_rom[n].1 = k;
                                app.cs.sram_special[n] = disk_if;
                            }
                            if !disk_if && let Some(sc) = app.misc.sram_ctl.as_mut() {
                                let _ = sc.load_slot(
                                    &mut app.m,
                                    n,
                                    &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                                    st,
                                    tsc_hz,
                                ); // 그 자리만 (다른 자리·펌웨어 SRAM 의 바뀐 내용은 그대로)
                            }
                            let mp = if disk_if {
                                "FDC"
                            } else {
                                ch.mapper.map_or("?", |x| x.name())
                            };
                            app.disp.toast.f(
                                S::MbSlotInserted,
                                format_args!(
                                    "{}: {} ({})",
                                    n + 1,
                                    cpath.rsplit('/').next().unwrap_or(cpath),
                                    mp
                                ),
                            );
                            if !disk_if {
                                app.cur.recent.add(0, cpath, ""); // 최근 파일 (9.0.23 `cart_insert_file` → `recent_add(0, …)`)
                            }
                            if !disk_if && !nextor && n < msx::CART_SLOTS {
                                new_cart = Some(n);
                            }
                            if app.menu.slot_back.is_some() || app.menu.hard_back.is_some() {
                                // 슬롯 창·하드 디스크 창: 리셋하지 않고 계속 (창의 F5 로 직접)
                            } else if (n == 1 && !slot_expanded) || app.reset.after_cart {
                                // 9.0.23 after_cart_insert: forced = n == 1 && !M->expand
                                msx::reset(&mut app.m);
                            } else {
                                app.misc.mode = app.misc.mode.with_paused(true);
                            }
                            // 9.0.23 fe.c:5098 — 확장기 안 칸에 확장 슬롯에서 안 도는 롬을 꽂으면 안내 (롬은 그대로 꽂음)
                            if !disk_if
                                && msx::cart_in_expander(&app.m, n)
                                && msx_core::romdb::noexp_rom(&cart_buf[..size])
                            {
                                app.disp.toast.f(S::MbNoexpRom, format_args!(""));
                            } else if !disk_if {
                                let xml = app.gamedb.as_ref().map_or(ldb.xml, |g| &g.0[..g.1]);
                                db_notice(
                                    &mut app.disp.toast,
                                    &app.m,
                                    app.cs.specials.game(n),
                                    xml,
                                    shell::gamedb::tier(&spec.prof),
                                );
                            }
                        }
                        Err(e) => {
                            let mut tmp = [0u8; 100];
                            let mut w = Cursor { b: &mut tmp, n: 0 };
                            let _ = write!(w, "{e:?}");
                            let k = w.n;
                            app.disp.toast.f(
                                S::MbSlotFail,
                                format_args!(
                                    "{}: {}",
                                    n + 1,
                                    core::str::from_utf8(&tmp[..k]).unwrap_or("?")
                                ),
                            );
                        }
                    }
                }
                _ => {}
            }
            if app.want.hd2 {
                (nex.tape, nex.disk_b, nex.vhd) = (None, None, None); // 슬레이브 하드 고르기 창: 하드 이미지만 받음 (9.0.23 browse_slot 17)
            }
            // 가상 하드 폴더 고르기 창(`app.want.vhd`)의 결과 (9.0.23 `vb_key_i`·`vb_save`): 설정(`ini`·`cur`)은 여기서 바꾸고, USB 를 쓰는 연결·끊기는 `st` 를 놓은 뒤 아래(`vhd_job`)에서
            let mut vhd_job: Option<VhdJob> = vhd_pick_open(
                VhdPick {
                    want_vhd: app.want.vhd,
                    toast: &mut app.disp.toast,
                    m: &app.m,
                    cur: &mut app.cur,
                },
                t,
                tsc_hz,
                &mut *st,
                &mut ini,
                &mut rt_bufs,
                &mut nex,
            );
            if let Some(tp) = nex.tape.take() {
                app.m.dev.io.tape.insert(Some(tp.buf), tp.size);
                app.cs.tape_name.1 = tp.path_len.min(io_svc::PATH_MAX);
                app.cs.tape_name.0[..app.cs.tape_name.1]
                    .copy_from_slice(&nex.path_t[..app.cs.tape_name.1]);
                let p = core::str::from_utf8(&nex.path_t[..tp.path_len]).unwrap_or("?");
                app.disp.toast.f(
                    S::MbTapeIn,
                    format_args!("{}", shell::mediactl::split_path(p).1),
                );
                app.cur.recent.add(2, p, "");
            }
            if nex.auto_missing {
                app.disp.toast.f(S::RecGone, format_args!(""));
            }
            if let Some((pl, size)) = nex.hard.take() {
                // 실행 중 하드 넣기 (9.0.23 A_HD_INSERT → hd_insert): 가상 하드 폴더가 잡혀 있으면 거절 · 이어 줄 카트리지(IDE 계열 또는 X86MSX VHD)가 없으면 `hd_auto_cart` ·
                // 있으면 IDE 에 붙이고, 가상 하드 카트리지면 장치 2(C:)로 잇는다(`vhd_img`) — 섹터는 쓸 때 USB 에서 읽는 길(`HardDisk`)
                // 이미지 안 DOS 종류를 한 번 읽어 둠 (하드 디스크 창에 "MSX-DOS2"·"Nextor 3" 로 보임). 읽는 곳은 넣는 일을 받는 이 자리 하나뿐
                let hd_slot = usize::from(app.want.hd2);
                app.menu.hard_dos[hd_slot] = (0, 0);
                let mut probed = None;
                if usb_ok && app.link.bhd.is_none() && scsi_hd.is_none() {
                    if rt_bufs.is_none() {
                        rt_bufs = hal::uefi::alloc_pages(t, msx::ROM_MAX, false)
                            .zip(hal::uefi::alloc_pages(t, io_boot::CH, false));
                    }
                    probed = rt_bufs.as_mut().map(|(_, sb)| {
                        let img = core::str::from_utf8(&nex.path_h[..pl]).unwrap_or("");
                        let secs = (size / 512).min(u64::from(u32::MAX)) as u32;
                        shell::hdprobe::probe(
                            &mut usbmenu::ImgSectors::new(&mut *st, tsc_hz, img, &mut sb[..], secs),
                            secs,
                        )
                    });
                    if let Some(pr) = probed {
                        app.menu.hard_dos[hd_slot] = (pr.kind, pr.nx_ver);
                    }
                }
                if app.want.hd2 {
                    // 9.0.23 hd2_insert: 가상 하드 폴더가 잡혀 있으면 거절(`S_HD_EXCL_VHD`) · 이어 줄 카트리지가 없으면 알림 (9.0.23 은 `hd_auto_cart` 로 꽂지만 마스터가 있으면 카트리지는 이미 있다 — 카트리지만 따로 뺀 구석은 안 함) · 아니면 슬레이브에 붙임
                    if vhd_any!() {
                        app.disp.toast.f(S::MbHdVhd, format_args!(""));
                    } else if !hd_cart_ok!() {
                        app.disp.toast.f(S::MbHdNoide, format_args!(""));
                    } else {
                        app.hd2_connect(&mut vhd_loc!(), t, pl, size, &nex.path_h);
                    }
                } else if vhd_any!() {
                    app.disp.toast.f(S::MbHdVhd, format_args!("")); // 3.8.2: 하드 이미지와 가상 하드는 둘 중 하나만
                } else {
                    let mut go = true;
                    let mut ask_ver: Option<u8> = None; // 고르기 창을 열어야 함 (이미지 안 NEXTOR.SYS 버전)
                    if !hd_cart_ok!() && usb_ok && app.link.bhd.is_none() && scsi_hd.is_none() {
                        // 9.0.23 hd_auto_cart: 이미지 안 DOS 종류(`hdprobe`)로 — MSX-DOS2(MSX2) = Sunrise(11), MSX-DOS1 = X86MSX VHD NEXTOR2.X(49), 그 밖·꽂기 실패 = 고르기 창(15)
                        if let Some(pr) = probed {
                            let kind = shell::hdprobe::auto_kind_of(pr, app.m.dev.video.vdp.v9938); // NEXTOR.SYS 면 버전으로 2.X·3.X
                            if kind == 0 {
                                ask_ver = Some(pr.nx_ver);
                            } else {
                                match shell::cartctl::free_cart_slot(&app.m) {
                                    None => {
                                        no_slot_toast(&mut app.disp.toast); // 9.0.23: disp.toast(S_NO_FREE_SLOT) 하고 끝
                                        go = false;
                                    }
                                    Some(sn) => {
                                        if !msx_core::spcat::by_kind(kind)
                                            .is_some_and(|sp| hd_cart_put!(sn, sp, &mut *st))
                                        {
                                            ask_ver = Some(pr.nx_ver); // special_apply 가 실패하면(롬 없음 등) 고르기 창
                                        }
                                    }
                                }
                            }
                        }
                    }
                    if let Some(v) = ask_ver {
                        let mut path = [0u8; io_svc::PATH_MAX];
                        path[..pl].copy_from_slice(&nex.path_h[..pl]);
                        hd_ask = Some((pl, size, v, path)); // 창은 `st` 를 놓은 뒤 아래에서
                        go = false;
                    }
                    if go {
                        app.hd_connect(&mut vhd_loc!(), t, pl, size, &nex.path_h);
                    }
                }
            }
            if let Some((pl, size, ver, path)) = hd_ask.take() {
                // 9.0.23 hd_cart_ask(0, …) → 창 15: NEXTOR2.X / NEXTOR3.X 를 골라 마지막 빈 슬롯에 꽂은 뒤 이어서 연결 (`hd_cart_chosen`), Esc·N = 취소 (`hd_cart_cancel`)
                let ans = ask_window!(shell::askwin::Kind::HdCart, ver);
                f0 = hal::time::tsc();
                if let shell::askwin::Answer::Yes(sel) = ans
                    && app.hd_cart_chosen(
                        &mut usbio,
                        &mut rt_bufs,
                        &ini,
                        &mut vhd_on,
                        t,
                        tsc_hz,
                        sel,
                    )
                {
                    app.hd_connect(&mut vhd_loc!(), t, pl, size, &path);
                }
            }
            if let Some(job) = vhd_job.take() {
                // 고르기 창은 `st` 를 놓은 뒤 여기서: 연결인데 하드용 카트리지가 없었으면 (9.0.23 `hd_cart_ask(2, …)` → 창 15) 띄워 답을 받아 넘김
                let ans = match job {
                    // 폴더의 NEXTOR.SYS 버전(MSX-DOS 만 있으면 2)으로 묻지 않고 꽂는다: 2 = NEXTOR2.X, 3 = NEXTOR3.X (마스터님과 정함). 모르면 고르기 창
                    (_, false, Some(ver @ (2 | 3))) => {
                        Some(shell::askwin::Answer::Yes(usize::from(ver - 2)))
                    }
                    // NEXTOR.SYS 없이 MSX-DOS(MSXDOS2.SYS·MSXDOS.SYS)만 든 MSX2 이상 폴더: 묻지 않고 IDE (Sunrise) 로 (마스터님: 안내창 없이 알아서). `hd_cart_chosen` 2 = Sunrise
                    (_, false, Some(4)) => Some(shell::askwin::Answer::Yes(2)),
                    // 버전을 모르면 묻지 않고 NEXTOR2.X (이미 꽂힌 하드용 카트리지가 있으면 `hd_cart_chosen` 이 그대로 둠)
                    (_, false, Some(_)) => Some(shell::askwin::Answer::Yes(0)),
                    _ => None,
                };
                app.vhd_job_finish(&mut vhd_loc!(), t, tsc_hz, job, ans);
            }
            if let Some((from, to)) = nex.vhd_raise.take()
                && let Some(di) = app.want.vhd
                && ini.vhd_dir(usize::from(di)).is_some()
            {
                // 9.0.23 `vb_save`: 연결 알림 뒤에, 폴더가 커서 용량을 올렸음을 알림
                app.disp
                    .toast
                    .two(S::VbRaised, format_args!("{from} MB -> {to} MB"));
            }
            if vhd_remount
                && (0..msx_core::vhd::VHD_N).any(|i| ini.vhd_dir(i).is_some())
                && usb_host_attach(
                    t,
                    &mut app.m,
                    &mut usbio,
                    &mut app.link.fwv,
                    tsc_hz,
                    &mut fw_host_p,
                    false,
                )
            {
                // 9.0.23 vhd_mount_all: 폴더가 있으면 USB 호스트를 달고 (하드 이미지를 옛 캐시 길로 쓰는 중이면 못 달아 안 올림) 다시 마운트
                if app.m.dev.vhd_dirty() {
                    let _ = blocking(&mut app.sd.dev, &mut app.pace, &mut app.perf, || {
                        app.m.dev.vhd_sync(0)
                    });
                }
                app.m.dev.vhd_unmount_all();
                let ide = vhdboot::sunrise_mode(&app.m, &app.cs.specials);
                let _ = vhdboot::mount_all_with(&mut app.m, &ini, ide, &mut |_| {}, &mut |i, e| {
                    if e == "full" {
                        vn_mask |= 1 << i;
                    }
                });
            }
            let mut new_disk_b = None;
            if let Some(db) = nex.disk_b.take() {
                new_disk_b = db
                    .buf
                    .get(..db.size)
                    .map(|d| (msx_core::romdb::sha1_hex(d), db.path_len));
                app.m.dev.media.fdc.insert(
                    1,
                    db.buf,
                    !disk_write
                        || core::str::from_utf8(&nex.path_b[..db.path_len])
                            .is_ok_and(usbmenu::read_only_path),
                );
                app.cs.pick_name_b[..db.path_len].copy_from_slice(&nex.path_b[..db.path_len]);
                len_b = db.path_len;
                swapped = Some((swapped.map_or(0, |s| s.0), db.size));
                app.cur.recent.add(
                    1,
                    core::str::from_utf8(&nex.path_b[..db.path_len]).unwrap_or(""),
                    "",
                );
            }
            media.set_disk_a(if len_a > 0 {
                core::str::from_utf8(&app.cs.pick_name[..len_a]).unwrap_or("")
            } else {
                ""
            });
            media.set_disk_b(if len_b > 0 {
                core::str::from_utf8(&app.cs.pick_name_b[..len_b]).unwrap_or("")
            } else {
                ""
            });
            if swapped.take().is_some() && disk_write {
                let a = (len_a > 0)
                    .then(|| core::str::from_utf8(&app.cs.pick_name[..len_a]).unwrap_or("?"));
                let b = (len_b > 0)
                    .then(|| core::str::from_utf8(&app.cs.pick_name_b[..len_b]).unwrap_or("?"));
                app.link.disk_sync = Some(usbmenu::DiskSync::new(a, b));
            }
            app.disp.scr.invalidate();
            app.hid.kb.release_all(&app.hid.remap, &mut app.hid.kbd16);
            app.m.dev.io.kbd.copy_from_slice(&app.hid.kbd16[..11]);
            // 탐색기에서 연 새 게임을 게임 DB 에 (쓰기는 아래 `db_flush`)
            let loaded = rt_dbs.map_or(&[][..], |d| d.xml);
            if let Some(n) = new_cart
                && let Some(hex) = app.cs.specials.game(n)
            {
                let mut nm = shell::toolwin::Txt::<160>::new();
                nm.push(rom_title(&app.cs.sram_rom[n]));
                app.db_auto_add(
                    t,
                    tsc_hz,
                    &mut usbio,
                    &mut set_scratch,
                    loaded,
                    &hex,
                    nm.as_str(),
                    false,
                );
            }
            let disks = [
                new_disk.map(|h| (h, (app.cs.pick_name, len_a))),
                new_disk_b.map(|(h, n)| (h, (app.cs.pick_name_b, n))),
            ];
            for (hex, path) in disks.into_iter().flatten() {
                app.db_auto_add(
                    t,
                    tsc_hz,
                    &mut usbio,
                    &mut set_scratch,
                    loaded,
                    &hex,
                    rom_title(&path),
                    true,
                );
            }
            app.pace.target = hal::time::tsc(); // 큰 이미지를 읽느라 늦었으면 따라잡지 않고 다시 맞춤
            app.perf.resume(app.pace.target);
            continue;
        }
        app.misc.mode = app.misc.mode.leave_ui(); // 메뉴·창 구간 끝 — 기계 방식으로
        app.prof.ui_end();
        // 가상 하드 되쓰기 (9.0.23 `vhd_frame`): MSX 가 쓴 것이 있고 쓰기를 2 초 쉬면 USB 의 폴더에 반영한다(한 프레임 40 ms 한도, 남으면 다음 프레임).
        // 소리가 나는 동안은 미룬다(펌웨어 파일 쓰기는 중간에 끊을 수 없어 소리가 끊김 — 마지막 소리 뒤 10 초, 최대 120 초). 메뉴·끝낼 때는 끝까지.
        // 쓰기가 안 되면 조용히 넘기지 않고 화면 띠로 이유를 알린다 (`shell::wnote`).
        if vhd_on {
            if app.m.dev.sound.audio[..app.m.dev.sound.audio_n]
                .iter()
                .any(|s| s.unsigned_abs() > 64)
            {
                vhd_sound_at = f0;
            }
            if app.m.dev.vhd_dirty() {
                let seq = app.m.dev.vhd_write_seq();
                if seq != vhd_seq || vhd_dirty_since == 0 {
                    vhd_seq = seq;
                    vhd_seq_at = f0;
                }
                if vhd_dirty_since == 0 {
                    vhd_dirty_since = f0;
                }
                let idle = f0 - vhd_seq_at >= tsc_hz * 2;
                let quiet =
                    f0 - vhd_sound_at >= tsc_hz * 10 || f0 - vhd_dirty_since >= tsc_hz * 120;
                if idle && quiet && f0 >= vhd_retry_at {
                    if app.m.dev.usb_can_write() {
                        // 기다리지 않는 되쓰기: 파일 쓰기는 IO 코어에 맡기고, 답이 오기 전이면 바뀐 채로 두고 다음 프레임에 이어 한다 (본 코어가 USB 를 기다리지 않음).
                        // `blocking` 으로 감싸지 않는다 — 그것은 사운드카드에 쌓인 소리를 지운다 (2026-12-16 실기: X86FC2 가 바꾼 INI 를 곡 중간 120 초째에
                        // 억지로 되쓰며 USB 등이 켜질 때마다 소리가 끊김). 소리가 나는 동안은 한 프레임에 쓰는 시간도 짧게 (나머지는 다음 프레임에)
                        let budget = if f0 - vhd_sound_at < tsc_hz * 10 { 3 } else { 40 };
                        let bad = app.m.dev.vhd_sync_nb(budget);
                        if bad > 0 {
                            let why = shell::wnote::Fail::from_werr(app.m.dev.usb_write_error())
                                .unwrap_or(shell::wnote::Fail::Other);
                            shell::wnote::post(shell::wnote::What::Vhd, why);
                            bootlog::diag_warn(format_args!(
                                "vhd write-disp.back failed ({}): {} - retry in 10 s",
                                app.m.dev.vhd_last_err(),
                                why.name()
                            ));
                            vhd_retry_at = f0 + tsc_hz * 10;
                        }
                    } else {
                        shell::wnote::post(shell::wnote::What::Vhd, shell::wnote::Fail::ReadOnly);
                        bootlog::diag_warn(format_args!(
                            "vhd: the USB cannot be written (write-protected) - changes stay in memory"
                        ));
                        vhd_retry_at = f0 + tsc_hz * 30;
                    }
                }
            } else {
                vhd_dirty_since = 0;
            }
        }
        // 어느 길로든(슬롯에서 빼기·다른 카트리지 꽂기·모두 빼기·상태 불러오기) 하드용 카트리지가 빠지면 가상 하드 마운트도 푼다
        let hard_cart_now = app.cs.specials.hard_cart_in(&app.m);
        if hard_cart_was && !hard_cart_now && vhd_any(&ini) {
            app.vhd_drop_all(&mut ini);
        }
        hard_cart_was = hard_cart_now;
        app.db_flush(tsc_hz, &mut usbio, &mut set_scratch);
        // 설정 자동 저장 (위 `sync_cur` 설명): 반 초마다 바뀌었나 보고, 바뀐 뒤 2 초·소리 없이 1 초면 쓴다
        if app.m.dev.sound.audio[..app.m.dev.sound.audio_n]
            .iter()
            .any(|s| s.unsigned_abs() > 64)
        {
            set_loud_at = f0;
        }
        // 전면창에서 음원을 잠깐 바꿔 쓰는 동안(파일 고르기로 나와 있을 때)은 자동 저장을 미룬다 — 잠깐 쓰는 음원이 파일에 안 나가게 (2026-12-28)
        let set_hold = app.midi.front_orig.is_some();
        // 창에서 설정을 저장했다: 그 뒤 값이 또 바뀌었을 수 있으니 "파일과 같음" 기준을 버리고 다시 견준다
        // (2026-12-28: 창에서 저장한 뒤 값을 켰을 때 값으로 되돌리면 파일에 중간 값이 남았음)
        if core::mem::take(&mut pers.wrote) && !core::mem::take(&mut set_own) {
            set_saved = 0;
        }
        if f0 >= set_check_at && !set_hold {
            set_check_at = f0 + tsc_hz / 2;
            sync_cur(
                &mut app.cur,
                &app.audio.mixer,
                &app.hid.inp,
                &video,
                &app.disp.icons,
                app.reset.flags(),
                &app.m.dev.video.vdp,
            );
            app.sync_env(
                (media.hard(), hd2_cur.as_str()),
                &mut pers,
                name,
                spec.prof.cmos_battery != 0,
            );
            match pers.settings_text(&app.cur, ini_hash) {
                Some(h) if h != set_saved || set_fail => {
                    if set_toast.asked() {
                        // 설정 창에서 저장을 눌렀다: 2 초(영구 실패 중이면 30 초)를 기다리지 않고 바로 시도하고,
                        // 또 실패하면 알림 띠를 다시 올린다 (띠 억제는 자동 재시도에만)
                        set_due = f0;
                        set_band = false;
                    } else if set_due == 0 {
                        set_due = f0 + tsc_hz * 2;
                    }
                }
                _ => {
                    set_due = 0;
                    if set_toast.on_idle(shell::doneroute::set_busy()) {
                        app.disp.toast.s(tr(S::NwSaved)); // 이미 파일과 같음
                    }
                }
            }
        }
        // 걸어 둔 설정 저장의 결과
        if let Some(code) = shell::doneroute::set_take() {
            let res = usbmenu::SaveRes::of_status(code);
            if res.fail().is_none() {
                set_fail = false;
                set_gap = 0;
                set_band = false;
                if set_toast.on_saved(set_due != 0) {
                    app.disp.toast.s(tr(S::NwSaved));
                }
                bootlog::diag_note(format_args!(
                    "settings saved ({}) in the background",
                    settings::PATH
                ));
            } else {
                settings_failed(res, &mut set_fail, &mut set_gap, &mut set_due, &mut set_band, f0, tsc_hz);
                set_toast.on_failed();
            }
        }
        if set_due != 0
            && !set_hold
            && f0 >= set_due
            // USB 가 빠져 있으면 기다림: 되풀이해도 실패할 뿐이고, 다시 꽂으면 바로 쓴다 (설정 창에서 저장을 누른 때는 해 보고 알림)
            && (set_toast.asked() || usbio.as_ref().is_none_or(|st| st.stick_present()))
            && !shell::doneroute::set_busy() // 값싼 검사를 앞에 (걸려 있는 동안 프레임마다 단축키 글을 만들지 않게)
            && (f0.saturating_sub(set_loud_at) >= tsc_hz
                // 설정 창에서 저장을 눌렀고 IO 코어에 요청만 거는 길이면 소리 중에도 바로 건다 (그 길은 기다리지 않아 소리를 해치지 않음)
                || (set_toast.asked()
                    && usbio.is_some()
                    && !pers.save_needs_wait(
                        &app.cur.shortcuts.unwrap_or_default(),
                        sc_file_last,
                    )))
        {
            set_due = 0;
            set_saved = pers.settings_text(&app.cur, ini_hash).unwrap_or(0); // 실패하면 `set_fail` 이 간격을 두고 다시 쓰게 함
            set_own = true; // 아래 쓰기는 방금 견준 글 그대로라 기준을 버리지 않는다
            set_fail = false; // 이번 시도가 실패하면 결과를 받을 때 다시 켠다 (걸어 둔 동안 같은 글을 또 걸지 않게)
            // 넘겨받은 USB 면 쓰기를 걸어만 두고 계속 돈다. 맡길 코어가 없는 길(펌웨어)과 드문 경우만 기다려 씀
            match usbio
                .as_mut()
                .and_then(|st| app.save_cur_post(&mut save_env!(), st))
            {
                Some(Some(Ok(()))) => {}
                Some(Some(Err(r))) => {
                    settings_failed(r, &mut set_fail, &mut set_gap, &mut set_due, &mut set_band, f0, tsc_hz);
                    set_toast.on_failed();
                }
                Some(None) => {
                    shell::wnote::post(shell::wnote::What::Settings, shell::wnote::Fail::TooBig);
                    set_toast.on_failed();
                }
                None => match app.blocking(|a| a.save_cur(&mut save_env!(), usbio.as_mut())) {
                    Some(Some(r)) => {
                        if r.fail().is_none() {
                            set_fail = false;
                            set_gap = 0;
                            set_band = false;
                            if set_toast.on_saved(false) {
                                app.disp.toast.s(tr(S::NwSaved));
                            }
                            bootlog::diag_note(format_args!("settings saved ({})", settings::PATH));
                        } else {
                            settings_failed(r, &mut set_fail, &mut set_gap, &mut set_due, &mut set_band, f0, tsc_hz);
                            set_toast.on_failed();
                        }
                    }
                    Some(None) => {
                        shell::wnote::post(shell::wnote::What::Settings, shell::wnote::Fail::TooBig);
                        set_toast.on_failed();
                    }
                    None => {}
                },
            }
        }
        app.emu_frame(&mut frame_env!(), false, f0, usbio.as_mut(), None);
        if app.cur.auto_ctrl == Some(false)
            || app.misc.mode.paused()
            || ctrl_hold != 0
            || app.cur.boot_ctrl == Some(true)
        {
            auto_ctrl.skip();
        } else {
            let pc = app.m.cpu.pc;
            let code = [
                app.m.mem_read(pc),
                app.m.mem_read(pc.wrapping_add(1)),
                app.m.mem_read(pc.wrapping_add(2)),
            ];
            if auto_ctrl.frame(pc, code, &app.m.dev.video.vdp.vram[..]) {
                msx::reset(&mut app.m);
                ctrl_hold = CTRL_HOLD; // 다음 바퀴의 `power_ons` 확인은 이 값을 줄이지 않는다
                app.disp.toast.f(S::AutoCtrlToast, format_args!(""));
            }
        }
        // 남는 시간에도 키를 받아 둔다 (9.0.23: kbc_poll·input_poll(1))
        let i0 = hal::time::tsc();
        while hal::time::tsc() < app.pace.target {
            hal::uefi::ps2::poll(t, |b| app.hid.kb.push(b));
            hal::uefi::usbkbd::poll(t, |i, r| usb[i].report(r, &mut app.hid.kb));
            if let Some(st) = usbio.as_mut() {
                while let Some(r) = st.poll_key_report() {
                    own_kbd.report(&r, &mut app.hid.kb);
                }
            }
            // 헛돌면 열이 나므로 최대 1 ms 씩 재운다 (9.0.23 `ps_mwx_wait` 과 같음, 남은 시간보다 길게 자지 않음). 못 재우는 CPU 는 전처럼 돌며 기다림
            let nap = app
                .pace
                .target
                .saturating_sub(hal::time::tsc())
                .min(tsc_hz / 1_000);
            if !hal::cpu::nap(nap as u32) {
                for _ in 0..199 {
                    core::hint::spin_loop();
                }
            }
        }
        let now = hal::time::tsc();
        app.perf.add(Sec::Idle, now - i0);
        app.prof.add(Zone::Idle, now - i0);
        app.perf.frame_end(
            now,
            app.audio.snd.under,
            app.audio.snd.over,
            app.audio.snd.target(),
        );
        // 진단 기록(LogDiag, 시험판 전용): 기다리지 않고 IO 코어로 보낸다 — 앞 것이 걸려 있으면 1 초 뒤 다시
        // 부팅 기록(시험판 전용): 넘겨받은 USB 면 첫 프레임 뒤의 줄(무선 ATH·인터넷 시간·쓰기 실패 …)도 IO 코어로 이어 쓴다 — 결과는 `pump`
        if now > app.pace.target + app.pace.frame_tsc * 4 {
            app.pace.target = now;
            app.pace.resync += 1;
        }
    }
    // 쓰는 중인 상태 저장을 마저
    if let Some(why) = app.state_finish(usbio.as_mut(), tsc_hz) {
        say(t, format_args!("state save failed at exit: {why}\n"));
    }
    if app.romjob.wants.any() {
        app.blocking(|a| a.rom_finish(t, tsc_hz, &mut usbio, name)); // 읽던 롬이 있으면 켜고 나서 설정을 저장 (기다리는 동안 소리는 비움)
    }
    // 기종을 바꾸면 꽂힌 디스크·카세트를 새 기계에 다시 꽂도록 챙겨 둠
    if switch_to.is_some() {
        for (d, c) in carry.disk.iter_mut().enumerate() {
            let (path, len) = if d == 0 {
                (&app.cs.pick_name, len_a)
            } else {
                (&app.cs.pick_name_b, len_b)
            };
            let v = &app.m.dev.media.fdc.drv[d];
            c.keep(
                t,
                v.data
                    .as_deref()
                    .filter(|_| len > 0)
                    .map(|b| &b[..(v.size as usize).min(b.len())]),
                &path[..len],
                v.wp,
            );
        }
        let tp = &app.m.dev.io.tape;
        let data = (tp.loaded() && app.cs.tape_name.1 > 0)
            .then(|| &tp.data()[..tp.size().min(tp.data().len())]);
        carry
            .tape
            .keep(t, data, &app.cs.tape_name.0[..app.cs.tape_name.1], false);
    }
    // 끝낼 때 설정 저장 (9.0.23 `A_EXIT_NOW` 의 `settings_flush`) — 바뀐 것이 있을 때만
    sync_cur(
        &mut app.cur,
        &app.audio.mixer,
        &app.hid.inp,
        &video,
        &app.disp.icons,
        app.reset.flags(),
        &app.m.dev.video.vdp,
    );
    app.sync_env(
        (media.hard(), hd2_cur.as_str()),
        &mut pers,
        name,
        spec.prof.cmos_battery != 0,
    );
    if let Some(n) = switch_to {
        app.cur.set_machine(n); // 떠나는 기종의 기록은 위에서 남기고, 다음 기종을 설정에
    }
    // 걸어 둔 자동 저장이 있으면 끝까지 기다림 (끄거나 다시 켜기 전에)
    if usbio.as_ref().is_some_and(|st| !st.stick_present()) {
        bootlog::diag_warn(format_args!("exit: the USB stick is not connected (pulled out, or it stopped answering) - changes can not be saved"));
        say(t, format_args!("X86MSX: the USB stick is not connected - settings and disk changes of this run can not be saved\n"));
    }
    if shell::doneroute::set_busy()
        && let Some(st) = usbio.as_mut()
    {
        usbmenu::finish_all(
            st,
            &mut app.m.dev.media.fdc.drv,
            app.link.hard.as_mut(),
            app.link.disk_sync.as_mut(),
            tsc_hz,
        );
    }
    if let Some(code) = shell::doneroute::set_take() {
        let ok =
            usbmenu::SaveRes::of_status(code).report(shell::wnote::What::Settings, settings::PATH);
        set_fail = !ok; // 끝내기 때 도착한 실패도 아래 마지막 저장이 다시 시도하게
        say(
            t,
            format_args!(
                "settings: {} {}\n",
                settings::PATH,
                if ok { "saved" } else { "save failed" }
            ),
        );
    }
    if core::mem::take(&mut pers.wrote) {
        set_saved = 0; // 창에서 저장한 뒤 바뀐 것이 있을 수 있음 — 끝내기 저장이 다시 견주지 않고 씀
    }
    app.front_pick_forget(); // 전면창에서 잠깐 바꿔 쓴 음원이 남아 있으면 MSX 쪽 설정으로 (파일에도 다음 기종에도 안 넘어가게)
    if pers
        .settings_text(&app.cur, ini_hash)
        .is_some_and(|h| h != set_saved || set_fail)
    {
        match app.save_cur(&mut save_env!(), usbio.as_mut()) {
            Some(Some(r)) => {
                let ok = r.report(shell::wnote::What::Settings, settings::PATH);
                say(
                    t,
                    format_args!(
                        "settings: {} {}\n",
                        settings::PATH,
                        if ok { "saved" } else { "save failed" }
                    ),
                );
            }
            Some(None) => say(t, format_args!("settings: too big - not saved\n")),
            None => {}
        }
    }
    // 끝낼 때 진단 기록(LogDiag, 시험판 전용) — 걸린 것을 끝내고 마지막 값으로 한 번 더
    // 가상 하드: MSX 가 쓴 것을 USB 폴더에 끝까지 되쓴다 (9.0.23 `vhd_sync_all(0)`) — 못 쓰면 이유와 함께 알린다
    if vhd_on && app.m.dev.vhd_dirty() {
        let mut bad = if app.m.dev.usb_can_write() { 0 } else { 1 };
        for _ in 0..100_000 {
            if bad > 0 || !app.m.dev.vhd_dirty() {
                break;
            }
            bad = app.m.dev.vhd_sync(0);
        }
        if app.m.dev.vhd_dirty() || bad > 0 {
            let why = shell::wnote::Fail::from_werr(app.m.dev.usb_write_error()).unwrap_or(
                if app.m.dev.usb_can_write() {
                    shell::wnote::Fail::Other
                } else {
                    shell::wnote::Fail::ReadOnly
                },
            );
            bootlog::diag_warn(format_args!(
                "vhd write-disp.back at exit failed ({}): {}",
                app.m.dev.vhd_last_err(),
                why.name()
            ));
            say(
                t,
                format_args!(
                    "X86MSX VHD: changes NOT saved to the USB folders - {}\n",
                    why.name()
                ),
            );
        } else {
            note(
                t,
                format_args!("X86MSX VHD: changes saved to the USB folders\n"),
            );
        }
    }
    // 카트리지 SRAM·플래시·기종 펌웨어 SRAM: 바뀐 것을 모두 USB 의 SRAM\ 에 (9.0.23 sram_save_all — 옵트인 없이 기본, 넘겨받은 USB 든 펌웨어 길이든)
    if let Some(sc) = app.misc.sram_ctl.as_mut() {
        let k = if let Some(st) = usbio.as_mut() {
            usbmenu::finish_all(
                st,
                &mut app.m.dev.media.fdc.drv,
                app.link.hard.as_mut(),
                app.link.disk_sync.as_mut(),
                tsc_hz,
            );
            Some(sc.save_all(
                &mut app.m,
                tsc_hz,
                &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                &mut *st,
            ))
        } else {
            app.link.fwv.as_deref_mut().map(|fv| {
                sc.save_all(
                    &mut app.m,
                    tsc_hz,
                    &sram_src(&app.cs.sram_rom, &app.cs.sram_special, name),
                    fv,
                )
            })
        };
        if let Some(k) = k
            && (k > 0 || sc.sram.failed > 0)
        {
            say(
                t,
                format_args!(
                    "SRAM: {k} file(s) saved to SRAM\\ at exit ({} failed)\n",
                    sc.sram.failed
                ),
            );
        }
    }
    // 새 저장장치 구조(HdBlock): 밀린 쓰기를 다 보내고 장치 flush 까지 기다린 뒤 이미지를 닫는다
    if let Some(b) = app.link.bhd.as_mut() {
        let clean = b.flush(tsc_hz);
        say(
            t,
            format_args!(
                "IDE hard disk (block path): {} ({} errors){}\n",
                if !disk_write {
                    "read-only (writes refused)"
                } else if clean {
                    "saved"
                } else {
                    "NOT fully saved"
                },
                b.errors,
                if b.failed() {
                    ", write failure latched"
                } else {
                    ""
                }
            ),
        );
        if let Some(st) = usbio.as_mut() {
            let _ = st.close_block_image();
        }
    }
    // SCSI 하드디스크(메모리 이미지): 바뀐 64 KiB 조각을 USB 의 원래 파일에 제자리로 되돌려 쓴다 (옵트인 DiskWrite)
    if let Some((pl, sectors)) = scsi_hd {
        let path = core::str::from_utf8(&extra.path_h[..pl]).unwrap_or("?");
        let nd = scsi_dirty.map_or(0, shell::scsihd::Dirty::count);
        if !disk_write {
            say(
                t,
                format_args!("SCSI hard disk: read-only (writes refused)\n"),
            );
        } else if nd == 0 {
            say(
                t,
                format_args!("SCSI hard disk: no writes - nothing to save\n"),
            );
        } else if let Some(st) = usbio.as_mut()
            && let Some(scr) = hal::uefi::alloc_pages(t, io_boot::CH, false)
            && let Some(chunk) = hal::uefi::alloc_pages(t, io_boot::CH, false)
            && let Some(io) = app.m.dev.media.ide_io[0].as_deref_mut()
            && let Some(dirty) = scsi_dirty
        {
            usbmenu::finish_all(
                st,
                &mut app.m.dev.media.fdc.drv,
                app.link.hard.as_mut(),
                app.link.disk_sync.as_mut(),
                tsc_hz,
            );
            let (secs, chunks, errs) =
                usbmenu::scsi_write_back(st, tsc_hz, scr, chunk, path, io, sectors, dirty);
            say(
                t,
                format_args!(
                    "SCSI hard disk: saved {secs} sectors ({chunks} of {nd} changed 64 KiB chunks, errors {errs}){}\n",
                    if errs == 0 { "" } else { " - NOT fully saved" }
                ),
            );
        } else {
            say(
                t,
                format_args!(
                    "SCSI hard disk: {nd} changed chunks could NOT be saved (no memory or no USB)\n"
                ),
            );
        }
    }
    // 프린터 출력 저장 (끝낼 때, 옵트인 없이 기본 — 넘겨받은 USB 든 펌웨어 길이든)
    if app.prn.len > 0 || app.m.dev.io.printer.on {
        let path = if app.prn.mode == 2 {
            "Printer/PRINTER.PRN"
        } else {
            "Printer/PRINTER.TXT"
        };
        let res = if app.prn.len == 0 {
            None
        } else if let Some(st) = usbio.as_mut() {
            usbmenu::finish_all(
                st,
                &mut app.m.dev.media.fdc.drv,
                app.link.hard.as_mut(),
                app.link.disk_sync.as_mut(),
                tsc_hz,
            );
            Some(match hal::uefi::alloc_pages(t, io_boot::CH, false) {
                Some(scratch) => {
                    usbmenu::Vol::save(st, tsc_hz, path, &app.prn.buf[..app.prn.len], scratch)
                }
                None => usbmenu::SaveRes::Fail,
            })
        } else {
            app.link
                .fwv
                .as_deref_mut()
                .map(|f| usbmenu::Vol::save(f, tsc_hz, path, &app.prn.buf[..app.prn.len], &mut []))
        };
        match res {
            Some(r) => {
                r.report(shell::wnote::What::Print, path);
                say(
                    t,
                    format_args!(
                        "printer: {} bytes -> {path}: {} ({} lost)
",
                        app.prn.len,
                        r.text(),
                        app.prn.lost
                    ),
                );
            }
            None => say(
                t,
                format_args!(
                    "printer: {} bytes printed, nothing to save to
",
                    app.prn.len
                ),
            ),
        }
    }
    if let Some(hp) = fw_host_p {
        // SAFETY: 프로그램 수명의 영역(`FwUsbHost::new`)이고 기계는 더 이상 돌지 않는다 — 센 값만 읽는다.
        #[allow(unsafe_code)]
        // 기계에 빌려 준 펌웨어 USB 호스트의 센 값을 끝낼 때 읽음 (P5 에서 기계가 돌려주는 접근 함수로)
        let h = unsafe { &*hp };
        say(
            t,
            format_args!(
                "Multimedia firmware reads: {} calls, {} KiB, {} served from read-ahead, {} failed; slowest call {} us, total {} ms\n",
                h.reads,
                h.bytes >> 10,
                h.hits,
                h.fails,
                h.slow_us,
                h.total_us / 1000
            ),
        );
    }
    if let Some(st) = usbio.as_mut()
        && (app.link.disk_sync.is_some() || app.link.hard.is_some())
    {
        let (fok, hok) = usbmenu::finish_all(
            st,
            &mut app.m.dev.media.fdc.drv,
            app.link.hard.as_mut(),
            app.link.disk_sync.as_mut(),
            tsc_hz,
        );
        if let Some(ds) = app.link.disk_sync.as_ref() {
            say(
                t,
                format_args!(
                    "disks: {} ({} bytes written, {} errors)
",
                    if fok { "saved" } else { "NOT fully saved" },
                    ds.bytes,
                    ds.errors
                ),
            );
        }
        if let Some(hd) = app.link.hard.as_ref() {
            say(
                t,
                format_args!(
                    "IDE hard disk: {} ({} errors)
",
                    if !disk_write {
                        "read-only (writes refused)"
                    } else if hok {
                        "saved"
                    } else {
                        "NOT fully saved"
                    },
                    hd.errors
                ),
            );
        }
    }
    if app.m.dev.ext.synth.midi_rendered > 0 || app.m.dev.ext.synth.midi_idle_frames > 0 {
        note(
            t,
            format_args!(
                "MIDI synth: engine {:?}, {} samples rendered, {} idle frames skipped
",
                app.m.dev.midi_engine(),
                app.m.dev.ext.synth.midi_rendered,
                app.m.dev.ext.synth.midi_idle_frames
            ),
        );
    }
    if app.m.dev.io.midi.on || app.m.dev.sfg_midi().is_some() || app.m.dev.mm_midi().is_some() {
        note(
            t,
            format_args!(
                "MSX-MIDI: {} bytes sent by the program, {} to USB MIDI, {} received from USB MIDI{}\n",
                app.audio.midi_sent,
                app.audio.midi_usb,
                app.audio.midi_got,
                if usbio.as_ref().is_some_and(|u| u.has_midi()) {
                    ""
                } else {
                    " (no USB MIDI device)"
                }
            ),
        );
    }
    if par.on && switch_to.is_none() {
        // 일꾼 코어를 펌웨어로 돌아가기 전에 쉬게 한다. 짝 도우미는 먼저 놓아 준다(붙어 기다리면 안 나감).
        // 전에는 4 억 번 돌며 기다려 못 나가면 28 초쯤 멎었다 (2026-12-21 usb1221f·g·h 끝내기·다시 켜기 멈춤, `run.97 stopped 10s`) — 2 초까지만
        XP_PAIR.close();
        let end = hal::time::tsc() + tsc_hz * 2;
        let mut ok = POOL.stop(t, 1000);
        while !ok && hal::time::tsc() < end {
            ok = POOL.stop(t, 1000);
        }
        note(t, format_args!("workers: stopped={ok}\n"));
        if !ok {
            let mut line = shell::toolwin::Txt::<160>::new();
            let (join, came, left, launched) = POOL.stuck_report(&mut |id, work, tasks, place, apic| {
                let _ = write!(line, " w{id}(apic {apic}):{work}/{tasks} at {place}");
            });
            say(
                t,
                format_args!(
                    "workers: did not stop in 2 s - came {came} left {left} launched {launched}, worker:state/tasks at place (1 loop 2 asleep over limit 3 asleep 4 par_for 5 picking 6 task 9 left){}, join slots {:?}\n",
                    line.as_str(),
                    join
                ),
            );
        }
    }
    // 부팅 기록(시험판 전용): IO 코어를 멈추기 전에 마지막으로 — 걸린 쓰기를 끝낸 뒤 기다려서 씀
    if switch_to.is_some() {
        carry.usbio = usbio.take(); // 넘겨받은 USB 는 돌려주지 않고 다음 기종이 그대로 씀
    }
    if let Some(mut st) = usbio.take() {
        // IO 코어에 걸려 있는 상태·SRAM·설정 쓰기가 있으면 컨트롤러를 돌려주기 전에 마저 끝나길 최대 15 초 기다림 (끝낼 때 깨지는 것이 멈춤보다 나쁨).
        // USB 가 빠졌으면 기다려도 안 끝나므로 기다리지 않음
        // 가상 하드·플로피 되쓰기도 함께 기다린다 (`finish_all` 5 초로 못 끝낸 것). USB 는 매번 확인(도중에 빠지면 바로 그만)
        let end = hal::time::tsc() + 15 * tsc_hz;
        let mut disks_left = false;
        while st.stick_present() {
            disks_left = usbmenu::exit_disks_step(
                &mut st,
                &mut app.m.dev.media.fdc.drv,
                app.link.hard.as_mut(),
                app.link.disk_sync.as_mut(),
                tsc_hz,
            );
            if !(exit_writes_pending() || disks_left) || hal::time::tsc() >= end {
                break;
            }
            core::hint::spin_loop();
        }
        if exit_writes_pending() || disks_left {
            bootlog::rec_now(format_args!(
                "exit: writes still pending (state/sram/settings {}, disks {disks_left})",
                exit_writes_pending()
            ));
        }
        // 마지막으로 도착한 결과를 가져와 실패면 기록·한 줄 (가져가지 않으면 영영 모름)
        let mut set_bad = false;
        if let Some(c) = shell::doneroute::set_take() {
            set_bad = usbmenu::SaveRes::of_status(c).fail().is_some();
        }
        let sram_bad = shell::doneroute::sram_take().is_some_and(|c| usbmenu::SaveRes::of_status(c).fail().is_some());
        let bg_bad = shell::doneroute::bg_take().is_some_and(|c| usbmenu::SaveRes::of_status(c).fail().is_some());
        if set_bad || sram_bad || bg_bad {
            bootlog::rec_now(format_args!("exit: late write failed (settings {set_bad}, sram {sram_bad}, state {bg_bad})"));
            say(t, format_args!("exit: a late write failed (settings {set_bad}, sram {sram_bad}, state {bg_bad})\n"));
        }
        // 설정만 한 번 더: USB 가 아직 있을 때만 (없으면 다시 써도 소용없음)
        if set_bad
            && st.stick_present()
            && let Some(Some(r)) = app.save_cur(&mut save_env!(), Some(&mut st))
        {
            let ok = r.report(shell::wnote::What::Settings, settings::PATH);
            say(t, format_args!("settings: retry {}\n", if ok { "saved" } else { "save failed" }));
        }
        if st.has_mouse() {
            note(
                t,
                format_args!(
                    "usbio: mouse events {}, MSX mouse port {}, pending MSX move {},{} buttons {}\n",
                    app.hid.inp.mouse_events,
                    app.m.dev.io.mouse_port + 1,
                    app.m.dev.io.mouse_cx,
                    app.m.dev.io.mouse_cy,
                    app.m.dev.io.mouse_btn
                ),
            );
        }
        let present = st.stick_present();
        match st.stop(t) {
            Ok(gs) => {
                note(
                    t,
                    format_args!("usbio: given back to firmware (status {gs:#x})\n"),
                );
                // 이 뒤 글은 파일에 못 남는다: 돌려준 USB 의 파일 길(SimpleFS)을 펌웨어가 다시 만들지 않음 (2026-12-21 usb1221k 실측: 펌웨어 쓰기 상태 2 = 볼륨 없음).
                // 그래서 결과만 UEFI 변수로 → 다음 부팅의 `~ last run> exit: …` 줄
                bootlog::rec_now(format_args!("exit: usb given back to firmware (stick present {present})"));
            }
            Err(e) => {
                bootlog::rec_now(format_args!("exit: usb not given back ({e:?})"));
                say(
                    t,
                    format_args!(
                        "usbio: did not stop ({e:?}) - reboot to restore the USB controller\n"
                    ),
                );
            }
        }
    }
    if let Some(d) = app.sd.dev.take() {
        snd_shutdown(d, t); // HDA: 링 비움 → 스트림·CORB/RIRB 정지 확인 → DPLBASE=0 → PCI 복원 → CRST=0 (마지막 소리가 되풀이되지 않게)
    }
    // 기종 바꾸기: 화면·펌웨어 볼륨을 넘기고 새 기종으로 다시 켬
    if let Some(n) = switch_to {
        carry.midi_cfg = Some((app.cur.midi, app.cur.sc55_set, app.cur.midi_synth));
        carry.midi = Some(app.midi_carry());
        carry.machine = Some(n);
        carry.same = same_restart;
        if same_restart {
            carry.hd[0].set(media.hard().as_bytes());
            carry.hd[1].set(hd2_cur.as_str().as_bytes());
        }
        carry.fwv = app.link.fwv.take();
        let Disp {
            vsync,
            mut scr,
            mn,
            gop,
            back,
            direct,
            icons,
            ..
        } = app.disp;
        scr.invalidate();
        carry.screen = Some(BootScreen {
            gop,
            vsync,
            mn,
            back,
            scr,
            video,
            icons,
            wc_pages,
            direct,
            blt_us,
            copy_us,
            mm_w,
            mm_h,
            vid_outs,
        });
        return true;
    }
    hal::uefi::clear_screen(t);
    // 끝낼 때의 점검 글은 시험판에서만 (제품판은 아무 글 없이 바로 끄거나 다시 시작 — 마스터님 2026-12-17)
    if reboot_after {
        bootlog::exit_ok(); // 정상 끝: 안 남기면 다음 부팅에 "지난 부팅이 끝나지 않았다" 경고가 뜸
        hal::uefi::reset_cold(t); // 돌아오지 않음 (런타임 서비스가 없으면 그냥 끝냄)
    }
    false
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    // A묶음 D2: 위치·메시지를 큰 글씨 화면·로그 파일·UEFI 변수에 남기고 키를 기다렸다가 다시 시작
    bootlog::panic_report(info)
}

// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

// [시험용 소스] diag 전용 — 제품판·개인판에 들어가면 안 됨

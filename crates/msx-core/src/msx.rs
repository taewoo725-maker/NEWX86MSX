// made in Kim.T.W. 수정일 : 2026-12-30
//! MSX 기계 (단계 2b + S1c + D1 + D2). 정답지: 9.0.23 `msx.c` 의 `msx_setup`(+ `regions.inc` 의 `rg_rom`·`rg_ram`·`rg_mapram`)·
//! `msx_exp_layout`(카트리지 슬롯 배치)·`reset_common`·`msx_reset`·`mapper_map`, I/O `ior_*`/`iow_*`(VDP·RTC·시스템 ID·PSG·PPI·매퍼),
//! `sync_int`, 줄 고리의 VDP 걸이, `msx_run_frame` 의 소리 섞기, 카트리지(`msx_insert_cart`·`memdev.inc` 의 SCC·쓰기 걸이),
//! `kernel/machine.c` 의 `machine_load`(롬 찾기·없는 롬 빼기).
//!
//! - 기계는 **기종 설정**([`Profile`], config.ini)으로 만든다: [`Spec::new`](롬 읽기·검사·영역 배치 계산) → [`build`](영역 메모리에 깔기·장치 만들기·켜기).
//! - 영역: 일반 롬(형식 20·39 …)·RAM(23 …, 본체 RAM 64 KiB 를 칸 위치대로)·매퍼 RAM(22, 포트 FCh~FFh).
//!   디스크·한자·DOS2·펌웨어·내장 카트리지 등 아직 없는 영역은 [`Spec::skipped`] 에 남기고 빼고 켠다(9.0.23 의 "없는 장치 빼고 실행"과 같은 모양).
//! - 장치 = VDP(아직 TMS9918A 만 — V9938 은 D3) · RTC(V99x8 기종 또는 `[CMOS] Enable CMOS=1`) · 시스템 ID(40h~42h, S1985) ·
//!   PSG(소리 합성) · PPI(슬롯·키보드·키 클릭) · 매퍼 RAM 포트 · 카트리지 슬롯 2개(기종의 External Slots, 9.0.23 배치 규칙).
//! - I/O 장치 번호 순서 = 9.0.23 `io_dev[]` 순서 (VDP < RTC < 시스템 ID < PSG < PPI < 매퍼). 9.0.23 에 늘 있는 나머지 장치
//!   (프린터·MSX-MUSIC·PSG2·MSX-AUDIO·MoonSound·한자 롬 포트)는 꺼져 있으면 읽기 FFh·쓰기 무시라 없는 것과 같다.
//!   다른 점: 9.0.23 의 VGM 서비스 포트(1Eh·1Fh, X86MSX 전용)는 아직 없음.
//! - [`IoObserver`] = I/O 하나하나를 보는 곳(프레임 비교 도구). 기본 `()` 는 아무것도 안 함(코드 없음).
//! - 소리: 프레임마다 [`Msx::audio`] 에 48 kHz 모노 16비트 (9.0.23 `msx_run_frame` 끝의 `psg.buf` 와 같은 값).

use core::sync::atomic::{AtomicBool, Ordering};
use rt_sched::ring::{SlotRing, SlotRx, SlotTx};
use crate::cart::{self, Cart, Mapper, SccWrite};
use crate::irq::{IrqLine, IrqLines};
use crate::machine::{Ctx, Devices, LINES_NTSC, Machine};
use crate::fdc::Fdc;
use crate::fdc765::Fdc765;
use crate::fw::Fw;
use crate::ide::{Ide, NoDisk, SectorIo};
use crate::mb89352::{IdeMedia, Mb89352};
use crate::wd33c93::Wd33c93;
use crate::opl4::Opl4Mem;
use crate::opll::Opll;
use crate::mem::{BLOCK, Claims, DISCARD_BLOCK, FIRST_FREE_BLOCK, MemoryMap};
use crate::midi::Midi;
use crate::midiuart::{Mc6850, Ym2148};
use crate::netcard::{NetCard, NetHost, NoHost};
use crate::printer::Printer;
use crate::profile::{MAX_REGIONS, Profile, RegionType};
use crate::psg::{FRAME_MAX, Psg};
use crate::rtc::Rtc;
use crate::machine::{LINES_PAL, TPL};
use crate::fmtchip::FmtDev;
use crate::mmdisk::{DiskHost, ImgVol};
use crate::mmusb::{MmUsb, NoUsb, UsbFile, UsbHost};
use crate::mmplay::Mp4Engine;
use crate::mmv9::{self, V9Mem};
use crate::mmvid::{MmVid, VidDev};
use crate::mvsnd::{MvFile, MvSnd};
use crate::vgmbuf::VgmBuf;
// Z80 클럭(Hz) `MSX_CLOCK_HZ` — MSX 마우스 시간 규칙(3 ms·1 초)과 OPL4 표본 시각의 기준
use msx_types::{Cycles, MSX_CLOCK_HZ, Port, SAMPLE_RATE_HZ};
use crate::vhd::{Vhd, VhdCtx, VhdHost};
use crate::vhdvol::{VhdIde, VhdIdeIo, VhdVols, VolsHost};
use crate::geo3d::Geo3d;
use crate::sched::Event;
use crate::v9990::V9990;
use crate::vdp::{VDP_H, Vdp, VdpKind};
use crate::z80::{CpuSwitch, Z80};

/// OUT 의 쓰기는 명령 시작보다 약 10 T 뒤 (9.0.23 `VDP_IO_DELAY`)
const VDP_IO_DELAY: i32 = 10;

/// I/O 장치 (9.0.23 `IoDev` 순서를 줄인 것). 값(1~39)이 I/O 사슬 차례 — `Devices::io_owns` 를 1 부터 차례로 묻는다.
/// 구조조정 P3-3: `DEV_*` 상수 39개를 enum 으로 (값·차례 그대로, 디스패치는 `match` — 동적 디스패치 없음)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum IoDev {
    Vdp = 1,
    Zem90,
    MegaRam,
    Psg2,
    Rtc,
    SysId,
    Psg,
    Ppi,
    Mapper,
    /// Microsol 디스크 컨트롤러(종류 63): I/O 포트 D0h~D7h 의 FDC (9.0.23 `ior_fdc63`·`iow_fdc63`, 포트 `(p & F8h) == D0h`)
    Fdc63,
    /// 한자·한글 글꼴 롬: 포트 D8h~DBh (9.0.23 `ior_kanji`·`iow_kanji`)
    Kanji,
    /// Gfx9000(V9990): 포트 60h~6Fh — 꽂았을 때만, GIDE(64h~6Fh)보다 앞 (9.0.23 `IOD_V9990`)
    V9990,
    /// Beer IDE(8255 포트 30h~33h)·GIDE(포트 64h~6Fh) — 카트리지가 꽂혀 있을 때만
    Beer,
    Gide,
    /// MSX-MUSIC(YM2413): 포트 7Ch(레지스터 번호)·7Dh(값)
    Opll,
    /// turbo R: S1990 시스템 제어(포트 E4h·E5h: R800·DRAM 모드), 타이머(E6h·E7h), 일시정지(A7h), PCM(A4h·A5h)
    S1990,
    TrTimer,
    TrPause,
    Pcm,
    /// MSX-AUDIO(Y8950): 포트 C0h(레지스터 번호·상태)·C1h(값)
    Y8950,
    /// MoonSound(OPL4): 포트 C4h~C7h(FM)·7Eh·7Fh(웨이브)
    Opl4,
    /// Makoto(YM2608): 포트 14h~17h (주소·자료 두 쌍)
    Makoto,
    /// MSX-MIDI(8251·8253): 포트 E8h·E9h·EAh·ECh~EFh — 켜졌을 때만 (9.0.23 `IOD_MIDI`, `dev_on(MDEV_MIDI)`)
    Midi,
    /// 프린터(포트 90h 상태·스트로브, 91h 자료): 늘 사슬에 있음 — 꺼져 있어도 읽기 FFh·`poked` (9.0.23 `IOD_PRN`, `ip_prn`)
    Prn,
    /// Joyrex PSG(TI SN76489): 포트 F0h 쓰기 전용 — 켜졌을 때만 (9.0.23 `IOD_JOYREX`, `m->joyrex`)
    Joyrex,
    /// MSX2+·turbo R F4 장치: 포트 F4h — `f4 != 0` 일 때만 (9.0.23 `IOD_F4`, `dev_on(MDEV_F4)`)
    F4,
    /// Matsushita 교환 I/O(ID 8) 포트 41h~4Fh — 기종 설정 종류 26·159 일 때만 (9.0.23 `IOD_MAT`).
    /// 9.0.23 은 사슬에서 System ID 보다 앞이라 40h 읽기(~8)를 먼저 답한다. 여기는 번호가 뒤라서 System ID 쪽이 `mat_sel()` 일 때 양보한다.
    Mat,
    /// Sony HBI-55 데이터 카트리지: 자기 i8255 포트 B0h~B3h — 카트리지가 꽂혀 있을 때만 (9.0.23 `IOD_HBI55`, `io_cart(MAPPER_HBI55)`)
    Hbi55,
    /// RS-232C 카트리지(NMS1210): 8251·8253 포트 80h~87h — 카트리지가 꽂혀 있을 때만 (9.0.23 `IOD_RS232`, `io_cart(MAPPER_RS232)`)
    Rs232,
    /// Gouda SCSI 카트리지(WD33C93): 포트 34h~36h — 카트리지가 꽂혀 있을 때만 (9.0.23 `IOD_GOUDA`, `ide_cart_io && io_cart(MAPPER_GOUDA)`)
    Gouda,
    /// X86MSX 네트워크 카트리지(netcard): 포트 28h~2Bh — 카트리지가 꽂혀 있을 때만 (9.0.23 `IOD_NET`, `IOS(net, m->net.enabled)`)
    Net,
    /// Music Module(NMS-1205) MC6850 MIDI UART: 포트 00h·01h·04h·05h — 켜졌을 때만 (9.0.23 `IOD_MMMIDI`, `uart_cart(UART_MC6850)`)
    MmMidi,
    /// V9968 포트 9Ch (F·FH 읽기·확장 레지스터 잠금) — V9968 일 때만 (9.0.23 `IOD_VDP9C`, `IOS(vdp9c, m->vdp.v9968)`)
    Vdp9c,
    /// Geo3D (V9968 롬팩 안 3D 기하 코프로세서): 포트 9Dh(인덱스·상태)·9Fh(데이터) — Geo3D 가 있고 VDP 가 V9968 일 때만 (9.0.23 `IOD_GEO3D`, `IOS(geo3d, m->geo3d && m->vdp.v9968)`)
    Geo3d,
    /// FM Towns 음원(YM2612 + RF5C68): 포트 18h~1Dh, Makoto 가 꺼져 있을 때 14h~17h, turbo R 이 아닐 때 A4h·A5h — 켜졌을 때만 (9.0.23 `IOD_FMTD`, `IOS(fmtd, m->fmd.on)`).
    /// 체인 순서는 turbo R PCM·Makoto 뒤(9.0.23 표 순서) — 둘이 먼저 받으면 여기까지 안 옴
    Fmtd,
    /// X86 Multimedia 소리 (포트 2Ch~2Fh, `Mapper::Mmedia` 카트리지가 있을 때만 — 9.0.23 `IOD_MVSND`, `IOS(mvsnd, io_cart(m, MAPPER_MMEDIA) >= 0)`)
    Mvsnd,
    /// X86 Multimedia 영상 쪽 포트 틀 24h~27h (영상 장치는 아직 없고 USB 직접 접근 명령 20h~29h 를 돌림 — 9.0.23 `IOD_MMVID`, `IOS(mmvid, io_cart(m, MAPPER_MMEDIA) >= 0)`)
    Mmvid,
    /// VGM 서비스(곡 파일 버퍼) 포트 1Eh·1Fh (9.0.23 `IOD_VGMSVC`, 늘 있음 — 버퍼 메모리를 빌려 주면 열림)
    VgmSvc,
    /// X86MSX 가상 디스크 하이퍼콜 포트 3Ah~3Fh (`Mapper::Vhd` 카트리지가 있을 때만 — 9.0.23 `IOD_VHD`, `IOS(vhd, m->vhd_on)`). 처리는 다음 명령 앞(`pre_step`)에서
    Vhd,
    /// AV 장치(포트 F5h~F7h): 기종 파일에 종류 101(NMS-8280 Digitizer) 줄이 있을 때만. 9.0.23 에는 없어 사슬 맨 끝 (2026-12-12).
    /// F5h = 내장 장치 켜기(쓰기 전용, 비트 3 = AV). F6h·F7h 쓰기는 늘 받고, 읽기는 F5h 비트 3 이 켜졌을 때만 대답 —
    /// 8280·400S 확장 롬(0374h)이 F7h 에 기본값 D3h 를 쓴 뒤(0399h) F7h 를 읽어 바깥 AV 장치를 찾으므로, 꺼진 동안 대답하면
    /// 내장 AV 를 꺼 버림. 그 뒤 F5h 에 FFh. 값은 기억해 돌려주기만.
    Av,
}

impl IoDev {
    /// 사슬 차례 (값 1~39 순서 — 9.0.23 `io_dev[]`, 40 = AV 는 R 에서 더함)
    const CHAIN: [IoDev; 40] = [
        IoDev::Vdp, IoDev::Zem90, IoDev::MegaRam, IoDev::Psg2, IoDev::Rtc, IoDev::SysId, IoDev::Psg, IoDev::Ppi, IoDev::Mapper, IoDev::Fdc63,
        IoDev::Kanji, IoDev::V9990, IoDev::Beer, IoDev::Gide, IoDev::Opll, IoDev::S1990, IoDev::TrTimer, IoDev::TrPause, IoDev::Pcm, IoDev::Y8950,
        IoDev::Opl4, IoDev::Makoto, IoDev::Midi, IoDev::Prn, IoDev::Joyrex, IoDev::F4, IoDev::Mat, IoDev::Hbi55, IoDev::Rs232, IoDev::Gouda,
        IoDev::Net, IoDev::MmMidi, IoDev::Vdp9c, IoDev::Geo3d, IoDev::Fmtd, IoDev::Mvsnd, IoDev::Mmvid, IoDev::VgmSvc, IoDev::Vhd,
        IoDev::Av,
    ];

    /// 사슬이 들고 있는 번호(1~40)에서 — 그 밖은 `None`
    #[inline(always)]
    fn from_u8(d: u8) -> Option<IoDev> {
        Self::CHAIN.get(usize::from(d).wrapping_sub(1)).copied()
    }
}

pub use crate::spcart::{DualPsg, Joyrex, MAKOTO_RAM_SIZE, MAKOTO_ROM_SIZE, MSX_AUDIO_MAX, Makoto, Mmedia, Moon, MsxAudio, Network};

/// 카트리지 슬롯 수 (9.0.23 `MSX_CART_SLOTS` = 8: 슬롯 1·2 를 둘 다 넷으로 나누면 1-0~1-3 + 2-0~2-3 — 확장은 [`expand_prof`], 기본 배치는 [`cart_layout`] 의 둘 안팎)
pub const CART_SLOTS: usize = 8;
/// 기종 내장 카트리지 자리 수 (9.0.23 `MSX_INT_N`)
pub const INT_CARTS: usize = 3;
/// 카트리지 자리 전부 (슬롯 A·B + 내장)
pub const CARTS_ALL: usize = CART_SLOTS + INT_CARTS;
/// 한 프레임 DAC 기록 수 (9.0.23 `pcm_t`·`pcm_v`)
const PCM_MAX: usize = 2048;

/// 카트리지 DAC 소리줄 (9.0.23 `pcm_da`·`pcm_t`·`pcm_v` — turbo R PCM 과 같은 줄, 지금은 popolon Flash-ROM SCC 의 DAC 만)
#[derive(Debug)]
pub struct Pcm {
    pub da: u8,
    pub last: u8,
    pub n: usize,
    pub t: [u32; PCM_MAX],
    pub v: [u8; PCM_MAX],
}
/// 롬 파일 크기 상한 (9.0.23 `MSX_ROM_MAX`)
pub const ROM_MAX: usize = 2 << 20;
/// 매퍼 RAM 상한 (9.0.23 `MSX_MRAM_MAX`)
pub const MRAM_MAX: u32 = 4096 * 1024;

/// I/O 를 보는 곳 (9.0.23 기록 도구의 `msx_io_hook` 자리). `write` = 쓰기, `now` = 그 명령 시작 시각.
pub trait IoObserver {
    fn io(&mut self, write: bool, port: Port, v: u8, now: Cycles);
}
impl IoObserver for () {
    #[inline(always)]
    fn io(&mut self, _: bool, _: Port, _: u8, _: Cycles) {}
}

/// 메모리 매퍼 RAM (9.0.23 `mram`·`mapper_reg`·`mapper_map`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MapperRam {
    /// 바이트 (2의 거듭제곱, 0 = 없음)
    pub size: u32,
    pub ps: usize,
    pub ss: usize,
    /// 영역 첫 블록
    pub first: u16,
    /// 포트 FCh~FFh
    pub reg: [u8; 4],
}

impl MapperRam {
    /// 9.0.23 `mapper_map`: 칸마다 16 KiB 조각
    pub fn map(&self, mem: &mut MemoryMap<'_>) {
        if self.size == 0 {
            return;
        }
        let nseg = self.size / 16384;
        for b in 0..8 {
            let seg = u32::from(self.reg[b >> 1]) & (nseg - 1);
            let blk = self.first + (seg * 2) as u16 + (b & 1) as u16;
            mem.slot_rd[self.ps][self.ss][b] = blk;
            mem.slot_wr[self.ps][self.ss][b] = blk;
        }
    }
}

/// 프로그램이 꺼 둔(음소거·스위치 끔) 음원으로 소리를 내려 하는지 살핀다 (9.0.14 "켜 주세요" 안내). 저장하지 않는다.
#[derive(Clone, Copy, Debug, Default)]
pub struct SndGate {
    /// 믹서에서 끈 채널 (비트 = [`Ch`] 번호)
    muted: u32,
    /// 보조 AY PSG(Yamanooto·MFR SCC+ 의 PSG)만 끔 (9.0.23 PSG2 채널)
    psg2_off: bool,
    /// 꺼 둔 음원에 소리를 켜는 쓰기가 온 채널 (껍데기가 [`Msx::take_snd_poke`] 로 읽음)
    poke: u32,
    /// 채널마다 마지막 레지스터 번호 (OPL4 웨이브 쪽은 `wave`)
    adr: [u8; Ch::N],
    wave: u8,
}

impl SndGate {
    pub const fn new() -> Self {
        Self { muted: 0, psg2_off: false, poke: 0, adr: [0; Ch::N], wave: 0 }
    }

    fn muted(&self, c: Ch) -> bool {
        self.muted >> c as u32 & 1 != 0
    }

    /// 꺼 둔 음원 `c` 에 포트 `p` 로 `v` 를 씀: 소리를 켜는 쓰기(키 켜기·음량)면 적어 둔다
    fn watch(&mut self, c: Ch, p: u8, v: u8) {
        let i = c as usize;
        let data = p & 1 != 0;
        if !data && !matches!(c, Ch::Joyrex | Ch::Pcm | Ch::Midi) && p != 0x7E {
            self.adr[i] = if matches!(c, Ch::Dual | Ch::Yamanooto) { v & 15 } else { v };
            return;
        }
        let a = self.adr[i];
        let on = match c {
            Ch::Mm => (0x20..=0x28).contains(&a) && v & 0x10 != 0 || a == 0x0E && v & 0x20 != 0 && v & 0x1F != 0,
            Ch::Ma => (0xB0..=0xB8).contains(&a) && v & 0x20 != 0 || a == 0xBD && v & 0x20 != 0 && v & 0x1F != 0 || a == 0x07 && v & 0x80 != 0,
            // OPL4: 7Eh·7Fh 웨이브(68h~7Fh 비트 7 = 키), C4h~C7h FM(B0h~B8h 비트 5)
            Ch::Ms if p == 0x7E => {
                self.wave = v;
                false
            }
            Ch::Ms if p == 0x7F => (0x68..=0x7F).contains(&self.wave) && v & 0x80 != 0,
            Ch::Ms => (0xB0..=0xB8).contains(&a) && v & 0x20 != 0,
            // YM2608·YM2612: 28h = 키 켜기 (위 네 비트), YM2608 의 SSG 음량
            Ch::Mk | Ch::Fmt => a == 0x28 && v & 0xF0 != 0 || c == Ch::Mk && p == 0x15 && (8..=10).contains(&a) && v & 0x1F != 0,
            // SN76489: 음량 쓰기(1cc1vvvv) 가 끔(15)이 아님
            Ch::Joyrex => v & 0x90 == 0x90 && v & 0x0F != 0x0F,
            // 보조 PSG: 음량 레지스터
            Ch::Dual | Ch::Yamanooto => (8..=10).contains(&a) && v & 0x1F != 0,
            // YM2151: 08h = 키 켜기
            Ch::Sfg => a == 0x08 && v & 0x78 != 0,
            // turbo R PCM: A4h = DAC 값
            Ch::Pcm => !data,
            // MIDI 데이터 포트의 Note On
            Ch::Midi => p == 0xE8 && v & 0xF0 == 0x90,
            _ => false,
        };
        if on {
            self.poke |= 1 << i;
        }
    }
}

/// 설정 창 소리 탭에서 켜고 끄는 MSX 포트 음원 (9.0.23 `snd_sws` 차례)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SndDev {
    Moon,
    DualPsg,
    Joyrex,
    Makoto,
    MsxMusic,
    MsxAudio,
}

impl SndDev {
    pub const ALL: [SndDev; 6] = [SndDev::Moon, SndDev::DualPsg, SndDev::Joyrex, SndDev::Makoto, SndDev::MsxMusic, SndDev::MsxAudio];

    /// 이 음원의 믹서 채널
    pub const fn ch(self) -> Ch {
        match self {
            SndDev::Moon => Ch::Ms,
            SndDev::DualPsg => Ch::Dual,
            SndDev::Joyrex => Ch::Joyrex,
            SndDev::Makoto => Ch::Mk,
            SndDev::MsxMusic => Ch::Mm,
            SndDev::MsxAudio => Ch::Ma,
        }
    }
}

impl<O: IoObserver> Msx<'_, O> {
    /// 지금 켜져 있는가 (소프트웨어에 보이는가)
    pub fn snd_dev_on(&self, d: SndDev) -> bool {
        match d {
            SndDev::Moon => self.ms_on(),
            SndDev::DualPsg => self.dual_on(),
            SndDev::Joyrex => self.joyrex_on(),
            SndDev::Makoto => self.makoto_on(),
            SndDev::MsxMusic => self.opll_on(),
            SndDev::MsxAudio => self.ext.msx_audio.iter().any(|a| a.on()),
        }
    }

    fn dual_on(&self) -> bool {
        self.ext.dual.on && !self.ext.dual.sw_off
    }

    fn joyrex_on(&self) -> bool {
        self.ext.joyrex.on && !self.ext.joyrex.sw_off
    }

    /// 믹서의 끔 상태를 알림 (`muted` 비트 = [`Ch`] 번호, `psg2_off` = 카트리지 보조 PSG 만 끔). 음량은 [`Msx::set_ch_vol`] 로 따로.
    /// SCC 채널 끔은 Yamanooto·MFR SCC+ 의 SCC 소리에도 (9.0.23 SCC 채널)
    pub fn set_snd_mute(&mut self, muted: u32, psg2_off: bool) {
        self.sound.gate.muted = muted;
        self.sound.gate.psg2_off = psg2_off;
    }

    /// 꺼 둔 음원에 프로그램이 소리를 내려 한 채널 비트를 가져가고 지운다
    pub fn take_snd_poke(&mut self) -> u32 {
        core::mem::take(&mut self.sound.gate.poke)
    }

    /// 쓰기 앞에서 꺼 둔 음원을 살핀다. `true` = 스위치로 끈 장치라 쓰기를 받지 않음
    fn snd_watch(&mut self, dev: IoDev, p: u8, v: u8) -> bool {
        let (c, off) = match dev {
            IoDev::Opll => (Ch::Mm, self.ext.music.force == 1 && (self.ext.music.opll_dev || self.cart_of(Mapper::FmPac).is_some())),
            IoDev::Opl4 => (Ch::Ms, self.ext.moon.sw_off),
            IoDev::Makoto => (Ch::Mk, self.ext.makoto.sw_off),
            IoDev::Joyrex => (Ch::Joyrex, self.ext.joyrex.sw_off),
            IoDev::Y8950 => (Ch::Ma, self.ext.msx_audio.iter().any(|a| a.sw_off)),
            IoDev::Pcm => (Ch::Pcm, false),
            IoDev::Fmtd => (Ch::Fmt, false),
            IoDev::Midi => (Ch::Midi, false),
            IoDev::Psg2 => {
                if self.ext.dual.on && (self.ext.dual.sw_off || self.sound.gate.muted(Ch::Dual)) {
                    self.sound.gate.watch(Ch::Dual, p, v);
                }
                if self.sound.gate.psg2_off && self.slots.carts.iter().flatten().any(|c| c.mapper.has_psg()) {
                    self.sound.gate.watch(Ch::Yamanooto, p, v);
                }
                return false;
            }
            _ => return false,
        };
        if off || self.sound.gate.muted(c) {
            self.sound.gate.watch(c, p, v);
        }
        // MSX-MUSIC·MSX-AUDIO 는 쓰기 길 안에서 거름
        off && !matches!(dev, IoDev::Opll | IoDev::Y8950)
    }
}

/// 설정 창의 장치 스위치 (9.0.23 `snd_sws[].set`): 끄면 장치가 없는 것처럼(카트리지·메모리는 그대로), 켜면 칩을 리셋하고 다시.
/// 장치가 아직 없으면 새로 켠다 — MoonSound 웨이브 롬·램, MSX-AUDIO 칩, Makoto 램은 미리 끼워 둘 것. 바라는 상태가 되었으면 `true`
pub fn snd_dev_set<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, d: SndDev, on: bool) -> bool {
    let was = m.dev.snd_dev_on(d);
    let now = m.cpu.cycles;
    let e = &mut m.dev.ext;
    match d {
        SndDev::Moon => {
            if on && !e.moon.moon_dev {
                e.moon.enable(true, None);
                e.moon.by_sw = true;
            } else if on && !was {
                e.moon.opl4.reset();
                e.moon.ms_pos = 0;
            }
            e.moon.sw_off = !on;
        }
        SndDev::DualPsg => {
            if on && !was {
                e.dual.on = true;
                e.dual.psg.reset(now);
            }
            e.dual.sw_off = !on;
        }
        SndDev::Joyrex => {
            if on && !was {
                e.joyrex.on = true;
                e.joyrex.sn.reset(now);
                e.joyrex.sn.buf_n = 0;
            }
            e.joyrex.sw_off = !on;
        }
        SndDev::Makoto => {
            if on && !was {
                e.makoto.reset();
            }
            e.makoto.sw_off = !on;
        }
        SndDev::MsxMusic => {
            if on && !was {
                e.music.opll.reset();
                e.music.opll_quiet = 0;
            }
            e.music.force = if on { 2 } else { 1 };
        }
        SndDev::MsxAudio => {
            if on && !e.msx_audio.iter().any(|a| a.installed()) {
                e.msx_audio[0].enable(true, None, 1);
                e.msx_audio[0].by_sw = true;
            }
            for a in e.msx_audio.iter_mut() {
                if on
                    && !was
                    && let Some(o) = a.opl.as_deref_mut()
                {
                    o.reset();
                    a.opl_pos = 0;
                }
                a.sw_off = !on;
            }
        }
    }
    m.io.invalidate();
    m.sync_int();
    m.dev.snd_dev_on(d) == on
}

/// 확장 음원·장치 (구조조정 P3-3). 실물이 카트리지인 것이 많다 — 최종적으로는 [`Cart`] 쪽으로 옮길 대상(계획 §2-1 "카트리지 독립 공간").
#[derive(Debug)]
pub struct Ext<'a> {
    /// FM Towns 음원 (YM2612 + RF5C68) — 없으면 None. 크기가 커서 기계 영역 밖에서 따로 잡아 빌린다 ([`enable_fmtown`])
    pub fmd: Option<&'a mut FmtDev>,
    /// VGM 서비스 곡 버퍼 (포트 1Eh·1Fh, FM Towns 장치와 따로 — 없으면 포트가 닫힘). 상태 저장에는 안 들어감
    pub vgs: Option<&'a mut VgmBuf>,
    /// Geo3D (V9968 롬팩 안) — 없으면 None. 74 KiB 라 기계 영역 밖에서 따로 잡아 빌린다 ([`enable_geo3d`])
    pub geo3d: Option<&'a mut Geo3d>,
    /// Joyrex PSG 카트리지(TI SN76489, 포트 F0h 쓰기 전용 — 특수 카트리지 14·기종 설정 종류 147·`enable_joyrex`): 켜짐 + 자기 칩 (9.0.23 `joyrex`·`sn`).
    /// 칩은 이 카트리지 객체 안에 있다(2026-11-28 카트리지마다 독립, [`Joyrex`])
    pub joyrex: Joyrex,
    /// Dual MSX PSG 카트리지(특수 카트리지 75: 자기 AY PSG 를 포트 10h~12h 에 둠, 12h 읽기 가능 — 9.0.23 `dualpsg` + `psg2`).
    /// 칩은 이 카트리지 객체 안에 있다(2026-11-28 — 9.0.23 은 Yamanooto·MFR SCC+ 와 `psg2` 하나를 나눠 씀). 그 둘의 PSG 는 [`Cart::psg`]
    pub dual: DualPsg,
    /// MSX-AUDIO(Y8950) 자리 둘 — 자리 0 = 기종 내장·첫 카트리지(마스터 C0h·C1h), 자리 1 = 둘째 카트리지(슬레이브 C2h·C3h).
    /// 칩·Music Module MIDI UART 는 그 자리 객체 안([`MsxAudio`], 2026-11-28 카트리지마다 독립 — 9.0.23 은 C0h·C1h 한 대)
    pub msx_audio: [MsxAudio<'a>; MSX_AUDIO_MAX],
    /// MoonSound(OPL4)
    pub moon: Moon<'a>,
    /// HRA! Y8960 카트리지(한 장)의 칩들 — 껍데기가 메모리를 잡아 끼움 ([`enable_y8960`]). 소리는 카트리지가 꽂혀 있을 때만
    pub y8960: Option<crate::y8960::Y8960<'a>>,
    /// Makoto 카트리지(SuperSoniqs YM2608, 특수 카트리지): 칩·칩 바깥·롬·램·48 kHz 칸 버퍼를 한 객체로 ([`Makoto`], 2026-11-28 카트리지마다 독립)
    pub makoto: Makoto<'a>,
    /// MSX-MUSIC(YM2413)
    pub music: MsxMusic,
    /// X86 Multimedia 카트리지(한 대)의 장치들 ([`Mmedia`] — 카트리지 자리, 2026-11-28)
    pub mm: Mmedia<'a>,
    /// 소프트웨어·롬 MIDI 음원
    pub synth: MidiSynth<'a>,
    /// 일꾼 코어와 함께 하기 (껍데기가 끼움 — MIDI 합성·영상 해독을 다른 코어에서, 결과는 혼자 할 때와 같음). 없으면 혼자
    pub fork: ForkRef<'a>,
    /// X86MSX 네트워크 카트리지(한 대, Mapper::Net)의 명령 틀과 호스트 ([`Network`] — 카트리지 자리, 2026-11-28)
    pub net: Network<'a>,
}

/// 장치 묶음 (구조조정 P3-3: 영역별 묶음 — 필드 이름·상태 기록 이름은 옮기기 전과 같음).
#[derive(Debug)]
pub struct Msx<'a, O: IoObserver = ()> {
    /// VDP·V9990·줄 시각
    pub video: Video<'a>,
    /// 본체 PSG·DAC 소리줄·믹서
    pub sound: Sound,
    /// 본체 I/O (PPI·키보드·조이스틱·마우스·RTC·S1985·F4·turbo R·프린터·테이프·한자 롬·MSX-MIDI)
    pub io: Io<'a>,
    /// 매퍼 RAM·기종 롬 배치·펌웨어·Matsushita·DOS2 뱅크
    pub sys: Sys,
    /// 디스크·하드
    pub media: Media<'a>,
    /// 카트리지 슬롯
    pub slots: Slots,
    /// 확장 음원·장치
    pub ext: Ext<'a>,
    /// 켜기(하드 리셋, [`reset`]) 횟수 — 껍데기가 "방금 다시 켰다" 를 아는 데 씀 (9.0.23 `power_on`). 상태 저장에는 안 들어감
    pub power_ons: u32,
    /// 이번 프레임 시작 시각 (9.0.23 `frame_start`)
    pub frame_start: Cycles,
    pub obs: O,
}

/// VDP·V9990 묶음 (구조조정 P3-3)
#[derive(Debug)]
pub struct Video<'a> {
    pub vdp: Vdp<'a>,
    /// 기종 설정이 정한 원래 VDP 종류 (9.0.23 `prof_vdp_kind(m->prof.vdp)`) — 본체 VDP 는 VDP 종류 설정에 따라 다를 수 있다 ([`resolve_vdp_kind`])
    pub vdp_base: VdpKind,
    /// Gfx9000 (V9990) — 없으면 None (9.0.23 `m->v9`, 메모리는 [`enable_v9990`] 으로)
    pub v9: Option<V9990<'a>>,
    /// 영상을 V9990 으로 내보낼 때 쓰는 그림 작업 메모리(약 1.7 MB). 껍데기가 끼움 — 없으면 화면 13·14 는 오류 6. 상태 저장에는 안 들어감 ([`enable_mmv9`])
    pub v9w: Option<V9Mem<'a>>,
    /// 카트리지 자체 화면(P4 = 15)의 그림 버퍼 (점 `0x00RRGGBB`, 작은 화면 [`crate::mmcart::SMALL_N`]·큰 화면 [`crate::mmcart::LARGE_N`] 점 이상). 껍데기가 끼움 — 없으면 P4 = 15 는 오류 6. 상태 저장에는 안 들어감 ([`enable_mmcart`])
    pub cartw: Option<&'a mut [u32]>,
    /// 이번 프레임의 V9990 줄 수·돌린 줄 (9.0.23 `msx_run_frame` 의 `vt`·`vl`)
    pub v9_vt: i32,
    pub v9_vl: i32,
    /// VDP 명령이 끝나는 시각 (CE 비트, 9.0.23 `vdp_busy_until`)
    pub vdp_busy_until: Cycles,
    /// R800 의 마지막 VDP 접근 시각 (9.0.23 `vdp_io_last`)
    pub vdp_io_last: Cycles,
    /// 이번 줄 시작 시각·줄 번호 (9.0.23 `line_start`·`cur_line` — 줄 고리가 알려 줌)
    pub line_start: Cycles,
    pub cur_line: u32,
}

/// 본체 소리 묶음: PSG·DAC 소리줄·믹서 (구조조정 P3-3)
#[derive(Debug)]
pub struct Sound {
    pub psg: Psg,
    /// 음소거·꺼진 칩 살피기 (설정 창 소리 탭)
    pub gate: SndGate,
    pub pcm: Pcm,
    /// turbo R PCM·카트리지 DAC 줄의 음량·끄기 (세부 믹서, 저장하지 않음)
    pub pcm_lines: msx_audio::lines::Lines<1>,
    /// 세부 믹서에서 남기는 음량·끄기 (설정 — 상태 파일에는 안 적음)
    pub line_cfg: linemix::LineCfg,
    /// 세부 믹서가 파형을 모으는 탭
    pub(crate) line_watched: Option<linemix::LineChip>,
    /// PCM(DAC) 대역 제한기 (소리 흐름의 일시 값이라 저장하지 않음)
    pub dac: msx_audio::dacband::DacBand,
    /// FM 칩 → 48 kHz 를 창 사인으로 할지 (설정, 저장하지 않음. 꺼져 있으면 9.0.23 과 같은 직선 보간)
    pub fm_sinc: bool,
    pub sinc: msx_audio::sincres::SincTab,
    /// 믹서 채널별 좌우 팬 (−100 왼쪽 … 0 가운데 … 100 오른쪽, 9.0.23 `m->pan[]` — 팬 없는 채널(KBD)은 [`Msx::set_ch_pan`] 이 0 으로 막음)
    pub pan: [i8; Ch::N],
    /// 채널별 최대 진폭 (9.0.23 `m->lvl[]`, 이번(마지막) 프레임의 합산값 기준, 상한 65535) — 믹서 창의 레벨 계기. 저장하지 않는 값이라 `Debug` 비교(저장·불러오기 시험)에서는 빠짐
    pub lvl: Meters,
    /// 믹서 음량 % (9.0.23 `ch_vol` 기본값)
    pub vol_psg: u8,
    pub vol_key: u8,
    /// I-O 동작음 음량 (처음 0 = 무음)
    pub vol_io: u8,
    /// I-O 동작음 만드는 곳
    pub io: crate::iosnd::IoSnd,
    /// 참 = 이 프레임 소리는 내보내지 않는다(최대 속도) — 동작음의 밀린 몫을 쓰지 않음
    pub io_hold: bool,
    pub io_resets: crate::iosnd::Tally,
    pub vol_scc: u8,
    /// MSX-MUSIC(YM2413) 음량 (믹서 기본 100)
    pub vol_mm: u8,
    /// MSX-AUDIO(Y8950) 음량 (믹서 기본 100)
    pub vol_ma: u8,
    /// 둘째 MSX-AUDIO(자리 1, C2h·C3h) 음량 (믹서 기본 100, 2026-11-28 — 9.0.23 에 없음)
    pub vol_ma2: u8,
    /// MoonSound 음량 (믹서 기본 100)
    pub vol_ms: u8,
    /// Makoto(YM2608 FM·ADPCM·리듬·SSG 모두) 음량 (믹서 기본 100)
    pub vol_mk: u8,
    /// SFG(YM2151/YM2164) 음량 (믹서 기본 100)
    pub vol_sfg: u8,
    /// turbo R PCM·카트리지 DAC 음량 (믹서 기본 100)
    pub vol_pcm: u8,
    /// Yamanooto 카트리지(SCC + 보조 PSG) 음량 (믹서 기본 100)
    pub vol_yam: u8,
    /// MFR SCC+ 카트리지(SCC + 내장 PSG) 음량 (믹서 기본 100)
    pub vol_mfr: u8,
    /// Joyrex PSG(SN76489) 음량 (믹서 기본 100)
    pub vol_joyrex: u8,
    /// 소프트웨어 MIDI 음원 음량 (믹서 기본 100)
    pub vol_midi: u8,
    /// Dual MSX PSG 음량 (믹서 기본 100)
    pub vol_dual: u8,
    /// FM Towns 음량 (믹서 기본 100)
    pub vol_fmt: u8,
    /// Y8960 카트리지 음량 (믹서 기본 100)
    pub vol_y8960: u8,
    /// X86 Multimedia 소리 음량 (믹서 기본 100)
    pub vol_mmx: u8,
    /// 이번 프레임 소리 (48 kHz 모노, 섞은 결과)
    pub audio: [i16; FRAME_MAX],
    /// 이번 프레임 소리의 왼쪽/오른쪽 (48 kHz, `..audio_n` 만 유효). 모노 음원은 양쪽에 같은 값 (9.0.23 gl=gr=256 가운데; 팬은 안 옮김)
    pub out_l: [i16; FRAME_MAX],
    pub out_r: [i16; FRAME_MAX],
    /// `out_l`·`out_r` 을 16비트로 자르기 전 값 (`..audio_n` 만 유효)
    pub wide_l: Wide,
    pub wide_r: Wide,
    pub audio_n: usize,
    /// 이번 프레임의 채널 입력판 (MSX 음원 / MIDI) — 믹서의 입력
    pub boards: Boards,
    /// 참 = 믹서를 바깥(셸의 고리)이 가진다: 프레임 끝에 판만 채우고 섞지 않는다. 바깥이 [`Sound::mix_down`] 을 부른다
    pub ext_mix: bool,
}

impl Sound {
    /// 믹서: 판 두 장(`boards`) → `audio`·`out_l`·`out_r`·`wide_*`·`lvl` (`audio_n` 표본)
    pub fn mix_down(&mut self) {
        crate::mixer::mix_down(
            &[&self.boards.msx, &self.boards.midi],
            self.audio_n,
            crate::mixer::MixOut { mono: &mut self.audio, l: &mut self.out_l, r: &mut self.out_r, wide_l: &mut self.wide_l.0, wide_r: &mut self.wide_r.0, lvl: &mut self.lvl.0 },
        );
    }
}

/// 본체 I/O 묶음 (구조조정 P3-3)
#[derive(Debug)]
pub struct Io<'a> {
    /// PPI 포트 C (키보드 행·카세트·LED·키 클릭)
    pub ppi_c: u8,
    /// 키보드 행 (0 = 눌림)
    pub kbd: [u8; 11],
    /// 행마다 Z80 이 읽은 횟수 (9.0.23 `kbd_row_reads` — 입력 계층이 "한 번은 읽힌 뒤 뗌"에 씀)
    pub row_reads: [u32; 11],
    /// 조이스틱 (1 = 눌림, 비트 0~5)
    pub joy: [u8; 2],
    /// MSX 마우스 (9.0.23 `msx.c`, openMSX MSXMouse 와 같은 규약): 포트의 8번 핀(PSG R#15 비트 4/5)을 바꿀 때마다
    /// X 위 4비트 → X 아래 → Y 위 → Y 아래. 3 ms 넘게 그대로면 처음부터. 이동량은 왼쪽·위가 +(PC 와 반대).
    /// -1 = 없음, 0 = 포트 1, 1 = 포트 2
    pub mouse_port: i8,
    /// 비트 0 왼쪽(단추 A), 1 오른쪽(단추 B)
    pub mouse_btn: u8,
    mouse_phase: u8,
    mouse_pin: u8,
    /// 쌓이는 중인 이동량 (MSX 방향)
    pub mouse_cx: i32,
    pub mouse_cy: i32,
    /// 읽는 중인 값
    mouse_lx: i32,
    mouse_ly: i32,
    mouse_t: Cycles,
    pub rtc: Rtc,
    /// S1985 (MSX-ENGINE) — 시스템 ID 포트·매퍼 읽기 값
    pub s1985: bool,
    pub sw_id: u8,
    pub s1985_addr: u8,
    pub s1985_ram: [u8; 16],
    /// F4 장치 종류: 0 = 없음, 1 = 보통(종류 33), 2 = 반전형(종류 34) (9.0.23 `prof.f4`)
    pub f4: u8,
    /// F4 장치 상태 바이트 (9.0.23 `f4_status`)
    pub f4_status: u8,
    /// AV 장치(포트 F5h~F7h)가 있는가 — 기종 파일 종류 101
    pub av: bool,
    /// AV 포트 F5h·F6h·F7h 에 마지막으로 쓴 값 (리셋 0)
    pub av_reg: [u8; 3],
    /// turbo R 장치 상태
    tr: TurboR,
    /// 프린터 포트 (90h·91h): 켜짐은 [`set_printer`], 쌓인 글은 `printer.take`, 꺼진 채 불렸는지는 `printer.poked`
    pub printer: Printer,
    /// 카세트 테이프 (BIOS 테이프 루틴 가로채기)
    pub tape: crate::tape::Tape<'a>,
    /// 한자 롬: (첫 메모리 블록, 바이트 수 — 0 이면 없음), 행 주소 마스크, 주소 레지스터 1·2
    kanji: (u16, u32),
    /// 한자 롬 행 주소 마스크: 0x7F = 대우 CPC-400 계열 한글 256KB 폰트 롬 (껍데기는 이 값을 보고 RCtrl 을 한자 변환 키로 — 9.0.23 key_event)
    pub kanji_hi_mask: u8,
    kanji_a: [u32; 2],
    /// MSX-MIDI 인터페이스 (8251 + 8253, 포트 E8h~EFh): 켜짐은 기종(`midi`)과 [`set_midi`]
    pub midi: Midi,
}

/// 매퍼 RAM·기종 롬 배치·펌웨어 묶음 (구조조정 P3-3)
#[derive(Debug)]
pub struct Sys {
    pub mapper: MapperRam,
    /// 본체 RAM 64 KiB 첫 블록 (칸 b = 이 + b)
    pub ram_first: u16,
    /// 다음 카트리지 롬을 둘 영역 블록
    pub free_block: u16,
    /// 기종 내장 펌웨어 매퍼·문절 변환·사전 (9.0.23 `m->fw` 중 Matsushita 를 뺀 것, [`crate::fw`]). SRAM 은 기계 메모리 영역 안 블록(상태 저장에 포함).
    pub fw: Fw,
    /// turbo R 내장 소프트웨어 스위치(9.0.23 `FirmwareSwitch`) — S1990 레지스터 5 비트 6 으로 읽힘. 기종을 만들 때 `Profile::fw_turbor` 에서 옴(상태 저장 안 함 — 껍데기 설정)
    pub fw_switch: bool,
    /// Matsushita 교환 I/O (9.0.23 `prof.matsushita != 0`·`FwDev.mat_*`). `mat_switch` = 앞면 스위치(프런트엔드가 `set_mat_switch` 로),
    /// `mat_turbo` = 포트 41h 로 켠 터보 비트, `mat_dirty` = SRAM 이 바뀜(저장 대기)
    pub mat_on: bool,
    pub mat_switch: bool,
    pub mat_turbo: bool,
    pub mat_dirty: bool,
    mat_pattern: u8,
    mat_c1: u8,
    mat_c2: u8,
    mat_addr: u16,
    mat_sram: [u8; 2048],
    /// turbo R DOS 2.3 뱅크 롬: (첫 메모리 블록, 8 KiB 블록 수) — 블록 수 0 이면 없음, 현재 뱅크(0~3)
    dos2: (u16, u16),
    dos2_bank: u8,
}

/// 디스크·하드 묶음 (구조조정 P3-3)
#[derive(Debug)]
pub struct Media<'a> {
    /// 디스크 컨트롤러 (9.0.23 `m->fdc`·`m->fdc765`) — 기종의 디스크 롬 영역이 있을 때(`fdc_kind` != 0)만 메모리에 레지스터가 보인다.
    pub fdc: Fdc<'a>,
    pub fdc765: Fdc765,
    /// 디스크 롬 종류(기종 장치 번호: 57·143 TC8566AF, 64·67 대우·내셔널·SVI-738, 65 필립스·소니, 0 없음)
    pub fdc_kind: i32,
    fdc_ps: usize,
    fdc_ss: usize,
    fdc_subslotted: bool,
    /// 디스크 롬이 기종 내장인가 (9.0.23 `msx_eject_cart` 의 `REGION_DISK_ROM` 검사 — 아니면 디스크 인터페이스 카트리지를 빼면 `fdc_kind` = 0)
    fdc_builtin: bool,
    /// 디스크 인터페이스 카트리지를 꽂는 동안 치워 둔 기종 내장 디스크 (종류·슬롯·서브슬롯·나뉨) — 빼면 되돌린다
    fdc_home: Option<(i32, usize, usize, bool)>,
    /// Sunrise IDE 호환(9.0.23 `ide_compat`): Sunrise·VHD 카트리지가 있으면 H.CHPU 훅(FDA4h) 동안 IX·IY 를 지킨다 — 한글 기종의 훅이 CALLF 로 한글 ROM 을 불러 IX·IY 가 바뀌면 드라이브 정보를 못 읽어 "Disk offline"
    ide_compat: bool,
    chput_n: usize,
    chput_sp: [u16; 4],
    chput_ix: [u16; 4],
    chput_iy: [u16; 4],
    /// Beer IDE: 8255 레지스터 4개(A·B·C·제어)와 16비트 자료 낱말, GIDE: 보조 상태
    beer_ppi: [u8; 4],
    ide_word: u16,
    gide_alt: u8,
    /// IDE 하드디스크(Sunrise IDE 카트리지가 쓴다). 저장소는 `ide_io` 로 끼운다(마스터·슬레이브).
    pub ide: Ide,
    pub ide_io: [Option<&'a mut dyn SectorIo>; 2],
    /// X86MSX 가상 디스크(`Mapper::Vhd` 카트리지)의 드라이브 문자 표 등과 호스트(가상 하드 볼륨). 호스트가 없으면 연결된 하드 없음. 저장하지 않는다
    pub vhd: Vhd,
    pub vhd_host: Option<&'a mut dyn VhdHost>,
    /// 가상 하드 볼륨 묶음(USB 폴더 C~H). `vhd_host` 가 없을 때 하이퍼콜이 이것을 씀 — 마운트·되쓰기는 [`Msx::vhd_mount`]·[`Msx::vhd_sync`]
    pub vhd_vols: Option<&'a mut VhdVols<'static>>,
    /// IDE 마스터·슬레이브를 받쳐 주는 가상 하드 번호 (9.0.23 `vhd_dos_idx`, IDE (Sunrise) 판 — `None` 이면 `ide_io` 를 씀). 저장하지 않는다
    vhd_ide: [Option<u8>; 2],
    /// X86 Multimedia 영상이 열어 둔 이미지(플로피 A:·B:·하드) 안 파일 (9.0.23 `vhd_hf`). 저장하지 않는다
    pub img_vol: ImgVol,
    /// 하드 디스크 이미지의 섹터를 바로 읽는 길 (9.0.23 `hd_rd_cb`) — 이어 주는 쪽이 없으면 하드 이미지 안 파일은 못 엶 ([`crate::mmdisk`])
    pub img_io: Option<&'a mut dyn SectorIo>,
    /// OUT 으로 불린 뒤 아직 처리 안 한 하이퍼콜 포트 (0 = 없음)
    vhd_pending: u8,
    /// MEGA-SCSI·WAVE-SCSI 의 MB89352 + SCSI 하드 디스크(ID 0). 디스크는 IDE 마스터의 것(`ide.dev[0]` 의 있음·섹터 수 + `ide_io[0]`)을 그대로 쓴다
    pub spc: Mb89352,
    /// Gouda SCSI 의 WD33C93 + SCSI 하드 디스크(ID 0, 포트 34h~36h). 디스크는 `spc` 와 같이 IDE 마스터의 것을 쓴다
    pub scsi: Wd33c93,
}

/// 카트리지 슬롯 묶음 (구조조정 P3-3)
#[derive(Debug)]
pub struct Slots {
    /// 카트리지 슬롯 (기본 슬롯, 서브슬롯) — 기종이 정함, `None` = 그 슬롯 없음
    pub cart_at: [Option<(usize, usize)>; CART_SLOTS],
    /// 카트리지 (0·1 = 슬롯 A·B, 2.. = 기종 내장)
    pub carts: [Option<Cart>; CARTS_ALL],
}

/// MSX-MUSIC(YM2413) (구조조정 P3-3, [`Ext::music`])
#[derive(Debug)]
pub struct MsxMusic {
    /// 기종에 내장(`Opll` 장치)인가, 칩 본체, 48 kHz 로 바꾸는 누산기·앞뒤 표본·무음 연속 표본 수
    opll_dev: bool,
    /// 소리 탭 스위치 (9.0.23 `msx_opll_force`): 0 기종·카트리지 따름 · 1 끔 · 2 켬 (저장하지 않음)
    force: u8,
    opll: Opll,
    /// 엔진 갈림길 (설정 — 상태 파일에 넣지 않음)
    alt: crate::engine::MusicAlt,
    opll_acc: u32,
    opll_prev: i32,
    opll_last: i32,
    opll_quiet: u32,
    /// 창 사인 변환용 최근 입력 표본 16 개 (설정으로 켠 때만 채움 — 저장하지 않음)
    hist: [i32; 16],
}

/// MIDI 음원 묶음 (구조조정 P3-3, [`Ext::synth`])
#[derive(Debug)]
pub struct MidiSynth<'a> {
    /// 소프트웨어 GM 음원(FM 방식 — 인스턴스 `GM_INST_SOLO`)과 그 메모리(약 1.1 MiB, 껍데기가 따로 잡아 빌려 줌). 상태 저장에 안 넣음(불러오면 음을 끔)
    pub gm: Option<&'static mut crate::gmsynth::Gm5>,
    /// 롬 음원: MT-32/CM-32L (Munt, 약 1.4 MiB) · SC-55/SC-55mkII (Nuked-SC55, 약 4.6 MiB). 메모리는 껍데기가 따로 잡아 빌려 주고 롬도 껍데기가 미리 넣어 연다.
    /// 고른 방식(`midi_synth`)이 이 음원이고 열려 있을 때만 쓰며, 아니면 `gm`(FM·SoundFont)으로 떨어진다 (9.0.23 `gm_set_mode` 의 순서).
    pub mt32: Option<&'static mut crate::mt32::Synth>,
    pub sc55: Option<&'static mut dyn crate::gs::GsSynth>,
    /// CM-32P (CM-64 의 PCM 쪽) 과 풀어 둔 웨이브 공간 — MT-32 가 소리를 낼 때 같은 MIDI 를 받아 채널 11~16 을 맡고 소리를 더한다 ([`enable_cm32p`])
    pub cm: Option<&'static mut crate::cm32p::board::Cm32p>,
    pub cm_waves: Option<&'static [u8]>,
    /// 고른 MIDI 음원 방식 (9.0.23 `MidiSynth`: Off · Fm · Sf2 · Mt32 · Sc55)
    pub midi_synth: crate::gmsynth::GmMode,
    /// 꺼 둔 MIDI OUT 단자 (비트 = `mididev::MDP_*`, 0 = 모두 켬 — [`Msx::set_midi_jack`]). 기계 틀이 있으면 그 틀(`MidiBus::jack_off`)에도 같은 값이 들어간다
    pub jack_off: u8,
    /// MIDI 단자에 꽂힌 기계들 (9.0.23 `midi_bus`, 약 60 KiB — 껍데기가 따로 잡아 빌려 줌). 있으면 바이트는 [`Msx::midi_feed`] 로 기계마다 나뉘고
    /// 소리는 기계마다 음량·좌우·끄기를 거쳐 MIDI 채널로. 없으면 소프트웨어 음원 한 대(`GM_INST_SOLO`, 방식 = `midi_synth`).
    pub midibus: Option<&'a mut crate::mididev::MidiBus>,
    /// 기계마다 실제로 소리 내는 음원 ([`Msx::midi_apply`] 가 정함 — MT-32·SC-55 엔진은 하나씩이라 첫 기계만, 나머지는 FM)
    pub midi_dev_eng: [MidiEngine; crate::mididev::MIDI_DEV_MAX],
    /// 롬 음원이 한동안 조용하면 렌더를 건너뜀 (MT-32: `is_active()` 가 거짓일 때, SC-55: 표본이 조용한 프레임이 이어질 때). 끄면 늘 렌더.
    pub soft_midi_idle: bool,
    /// 진단 세는 값: 롬 음원이 실제로 만든 표본 수와 건너뛴 프레임 수
    pub midi_rendered: u64,
    pub midi_idle_frames: u64,
    /// SC-55 조용한 프레임 연속 수 (MIDI 바이트가 오면 0)
    sc_quiet: u32,
    /// 롬·SoundFont 를 읽는 중인가 (껍데기가 여러 프레임에 나눠 읽는 동안 켬): 켜져 있으면 [`Msx::midi_apply`] 가 롬·SoundFont 를 고른 기계를 소리 없이 대기시킴 (FM 으로 떨어지지 않음)
    pub midi_wait: bool,
    /// 공간 음향·MT-32 소리 설정 (MIDI 탭 공간 음향 하위 탭 — [`Msx::set_midi_fx`])
    pub fx: MidiFx,
    /// 다음 렌더에 시각대로 넣을 GM·SC-55 바이트
    pend: MidiPend,
    /// 전면창이 보낸 GS 음원 단추 눌림 판 대기열 — 프레임 맨 앞에서 한 판씩 넣는다 ([`Msx::midi_buttons`]). 단추를 안 누르면 늘 비어 있어 아무 일도 안 한다
    btn: BtnQ,
    /// 전면창이 보낸 MT-32 앞면 단추 판 대기열 ([`Msx::midi_mt32_buttons`]) — 프레임 경계에서 음원이 이 코어에 있을 때 넣는다 (Munt 단추 흉내, 2026-12-12)
    mt_btn: BtnQ,
    /// MT-32 LCD 글 (전면창이 열려 있을 때 프레임 경계에서 받아 둠 — 사본·`gs_view` 가 읽음)
    mt_lcd: Option<[u8; 20]>,
    /// MT-32 쓰고 있는 부분음 수 (`mt_lcd` 와 같은 때 받아 둠)
    mt_voices: Option<u8>,
    /// MT-32 파트 막대·MIDI 표시등 (`mt_lcd` 와 같은 때 받아 둠)
    mt_meter: Option<([u8; 9], bool)>,
    /// MSX 보호용 맡김 자리 ([`enable_midipipe`]) — 껍데기가 따로 잡아 빌려 줌. 없으면 예전처럼 한 프레임 안에서 합성하고 끝날 때까지 기다린다
    pipe: Option<&'a mut MidiPipe<'a>>,
    /// 음원 객체(`gm`·`mt32`·`sc55`·`cm`)가 일꾼에 가 있나 (`pipe` 가 쥐고 있음 — 그동안 이 필드들은 비어 있다). 바뀌는 곳은 [`MidiSynth::pipe_step`]·[`MidiSynth::reclaim_keep`] 뿐
    away: bool,
    /// 일꾼에 가 있는 동안 전면창이 읽을 GS 음원 값 사본 (끝난 판에서 받음) — 평소(음원이 이 코어에 있을 때)는 음원을 직접 읽는다
    mirror: GsMirror,
    /// 전면창이 열려 있어 사본(`mirror`)이 필요한가 ([`Msx::midi_mirror`])
    want_mirror: bool,
    /// 맡김 세는 값 (진단): 맡긴 판 수 · 늦어 이 프레임 MIDI 를 무음으로 한 프레임 수 · 가득 차서 버린 바이트 수
    pub pipe_stat: PipeStat,
    /// 소리 빔 감시 (진단 — [`PipeStat::gaps`])
    gw: GapWatch,
    /// 프레임 끝에 UART 에서 바로 음원에 넘긴 바이트 수 (껍데기가 가져가 0 으로 — 상태 아이콘·파일 연주 멈춤 판단)
    pub uart_fed: u32,
    /// 일꾼 코어가 없는데 롬 음원이 프레임 시간을 너무 먹어 MIDI 소리를 껐다 (MSX 보호 — 설정을 바꾸면 다시 시도)
    shed: bool,
    /// 일꾼 없이 이 코어에서 돌린 합성 시간의 이동 평균 (Fork::clock 눈금)과 예산 60 % 를 넘은 연속 프레임 수
    cost: u64,
    over: u32,
    /// 미리 만들어 둘 쿠션 깊이 (프레임, [`CUSH_MAX`] 까지): 끝난 판의 소리를 이만큼 쌓아 둔 뒤에야 틀어 준다 — 한 번 늦어도 이것으로 메워 무음이 끼지 않는다.
    /// MSX 가 보내는 MIDI 는 [`CUSH_MSX`], 전면창 파일 연주는 껍데기가 [`CUSH_FILE`] 로 ([`Msx::midi_cushion`], 2026-12-13)
    cush_want: u8,
    /// 너무 느림 살피기: 2 초(120 프레임) 창 안의 프레임 수·쿠션이 비어 소리가 늦게 나간 프레임 수, 이미 알렸나
    slow_win: u32,
    slow_under: u32,
    slow_told: bool,
    /// 빨리 감는 중 (껍데기가 알려 줌): 건너뛰는 것이 정상이라 "너무 느림" 으로 세지 않는다
    pub fast: bool,
    /// 쿠션을 바라는 깊이까지 처음 쌓았나 (그 뒤로는 프레임마다 튼다). 맡김 길을 떠나거나 깊이를 늘리면 다시 쌓는다
    primed: bool,
    /// 롬 음원 MIDI IN 줄이 버린 메시지 수를 지난번에 읽은 값 ([`Msx::midi_pipe_stat_take`] 가 늘어난 만큼만 센다)
    in_drop_seen: u32,
    /// 기계마다 소리 크기 맞춤 배수 (Q12, [`crate::level`] 표 — GAIN 0 dB 에서 모든 기기를 SC-55mkII 크기로). 음원을 꽂거나 바꿀 때 [`MidiSynth::level_refresh`] 가 정한다
    /// (음원이 일꾼에 가 있어도 섞는 쪽이 읽을 수 있게 값으로 둠)
    dev_lvl: [i32; crate::mididev::MIDI_DEV_MAX],
    /// 기계 틀이 없을 때의 소프트웨어 음원 한 대의 크기 맞춤 배수 (Q12)
    solo_lvl: i32,
    /// 세부 믹서의 MIDI 채널 줄 (음원에 가는 바이트를 고침)
    lines: linemix::LineMidi,
}

/// 미리 만들어 두는 쿠션 깊이의 최대 (프레임). 2026-12-13: 예전(늦은 뒤에야 생기는 쿠션 — 첫 늦음은 16 ms 무음)을 바꿔, 처음부터 이만큼 쌓아 두고 튼다.
/// 늦은 프레임은 쿠션에서 꺼내 메우고, 일꾼은 입력 줄에 쌓인 프레임을 차례로 만들어 쿠션을 다시 채운다 (표본을 0 으로 두거나 건너뛰지 않음)
/// 2026-12-13: 4 → 6 (전면창 파일 연주를 6 프레임까지 — 느린 PC 의 XV-3080 처럼 무거운 음원이 몇 프레임 연달아 늦어도 메움)
pub const CUSH_MAX: usize = 6;
/// MSX 가 보내는 MIDI 의 쿠션: 1 프레임 (60 Hz 에서 약 17 ms 더 늦음 — 맡김 길 한 프레임과 합쳐 약 33 ms)
pub const CUSH_MSX: u8 = 1;
/// 전면창 파일 연주의 쿠션: 6 프레임 (약 100 ms 더 늦음 — 맡김 길 한 프레임과 합쳐 약 117 ms. 곡을 트는 일이라 늦음은 들리지 않고, 느린 프레임 여섯까지 연달아 메운다.
/// 2026-12-13: 3 → 6 — 느린 PC(Renoir) 의 XV-3080 이 빽빽한 곳에서 몇 프레임씩 늦는 것을 메우려고. MSX 가 보내는 MIDI 쪽([`CUSH_MSX`])은 그대로 작게)
pub const CUSH_FILE: u8 = 6;
/// 입력 줄 칸 수 (프레임): 일꾼이 이만큼 밀리면 그 프레임 표본은 건너뛰고 바이트는 다음 칸에 함께 싣는다
const IN_N: usize = 8;
/// 소리 줄 칸 수 (프레임): 바라는 쿠션보다 조금 여유
const OUT_N: usize = CUSH_MAX + 4;
/// 만들어 둔 조각이 이보다 많이 쌓이면 가장 오래된 것을 버린다 (일꾼이 한참 늦었다가 몰아 만든 때 — 지연이 끝없이 늘지 않게).
/// 바라는 깊이와 무관하게 정해, 쿠션을 줄인 때(파일 연주가 끝남)에는 버리지 않고 조용할 때 맞춘다
const OUT_LIMIT: usize = CUSH_MAX + 2;
/// 너무 느림 살피기 창 (프레임, 약 2 초)과 그 안에서 쿠션이 비어 소리가 늦게 나간 프레임이 이만큼이면 알린다
const SLOW_WIN: u32 = 120;
const SLOW_UNDER: u32 = 6;

/// [`MidiSynth::pipe_stat`] — 10 초 로그가 읽고 지운다
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PipeStat {
    /// 일꾼에 맡긴 판 수
    pub launched: u32,
    /// 아직 안 끝나 그 프레임 MIDI 를 무음으로 둔 프레임 수 (MSX 는 기다리지 않음)
    pub late: u32,
    /// 일꾼에 가 있는 동안 쌓는 칸이 차서 버린 MIDI 바이트 수
    pub dropped: u32,
    /// 끝난 판이 일꾼에서 돈 시간 중 가장 긴 것 (`Fork::clock` 눈금, 0 = 못 잼 — [`Fork::clock_fn`])
    pub max_ticks: u64,
    /// 끝난 판들이 일꾼에서 돈 시간의 합과 잰 판 수 (평균 = `busy_ticks / timed`, 2026-12-13)
    pub busy_ticks: u64,
    pub timed: u32,
    /// 판 하나에 함께 붙은 도우미 일꾼 수 가운데 가장 많은 것 (렌더하는 일꾼은 빼고 — 음원 한 대 안을 나눴을 때)
    pub helpers: u32,
    /// 일꾼이 없어 이 코어가 감당 못 해 MIDI 소리를 끈 횟수
    pub shed: u32,
    /// 늦은 프레임 가운데 미리 만들어 둔 소리(쿠션)로 메운 프레임 수 — `late - cushion` 이 실제로 MIDI 가 빈 프레임
    pub cushion: u32,
    /// 음원 한 대 안을 짝 도우미와 둘로 나눠 맡긴 판 수 (SC-8850 XP 두 칩)
    pub paired: u32,
    /// 무거운 롬 음원을 맡김 길 없이 이 코어(또는 기다리는 함께 하기)로 만든 프레임 수 — 맡김 자리·일꾼이 없을 때 (2026-12-13)
    pub inline: u32,
    /// 롬 음원 안 MIDI IN 줄(31.25 kbaud 선 흉내)이 차서 버린 메시지 수 (지난번에 읽은 뒤 늘어난 것, [`crate::gs::GsSynth::midi_dropped`])
    pub synth_dropped: u32,
    /// 읽을 때 롬 음원 MIDI IN 줄에 쌓여 있던 바이트 수 ([`crate::gs::GsSynth::midi_backlog`])
    pub backlog: u32,
    /// 늦었는데 쿠션도 비어 그 프레임에 MIDI 소리를 못 낸 프레임 수 (그 몫 표본은 빚으로 다음 판이 만들어 늦게라도 이어서 나감 — 0 으로 바꾸지 않음)
    pub under: u32,
    /// 빚·쿠션이 넘쳐 표본을 건너뛴 프레임 수 (이 PC 코어로는 못 따라갈 때만)
    pub skipped: u32,
    /// 이 PC 코어로는 이 음원이 너무 느리다고 (2 초 안에 여러 번 비거나 표본을 건너뜀) 처음 본 때 1 — 껍데기가 한 번 알린다
    pub too_slow: u32,
    /// 소리 빔 감시 (2026-12-16, 실기 INTRO.MID 0.5 초 끊김): MIDI 소리가 크게 나다가 [`GAP_MIN`] 프레임 넘게 조용했다가 다시 난 횟수와 그 첫 번째의 자세한 값
    pub gaps: u32,
    pub gap: GapInfo,
}

/// 소리 빔 하나의 자세한 값 ([`PipeStat::gap`]) — 조용한 동안 프레임마다 센 것
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GapInfo {
    /// 조용했던 프레임 수
    pub frames: u32,
    /// 그중 MIDI 소리가 정확히 0 인 프레임 (음이 사라진 것이 아니라 소리 자체가 빈 것)
    pub zero: u32,
    /// 그중 맡김 길(일꾼)로 돈 프레임 · 일꾼이 만든 조각을 꺼낸 프레임 · 늦은 프레임 · 쿠션도 빈 프레임
    pub piped: u32,
    pub took: u32,
    pub late: u32,
    pub under: u32,
    /// 그중 한가하다고 음원 계산을 건너뛴 프레임 · 소리를 끈(shed) 프레임 · 꺼낸 조각에 소리가 없다고 표시된 프레임
    pub idle: u32,
    pub shed: u32,
    pub silent_chunk: u32,
    /// 그동안 MSX 가 보낸 MIDI 바이트 · 그중 노트 온(9n) 상태 바이트
    pub bytes: u32,
    pub note_on: u32,
    /// 조용해지기 바로 전 1 초의 가장 큰 소리 · 다시 난 프레임의 소리
    pub before: i32,
    pub after: i32,
    /// 조용해진 프레임 번호 (MIDI 합성 프레임 셈)
    pub at: u32,
}

impl GapInfo {
    pub const EMPTY: Self = Self { frames: 0, zero: 0, piped: 0, took: 0, late: 0, under: 0, idle: 0, shed: 0, silent_chunk: 0, bytes: 0, note_on: 0, before: 0, after: 0, at: 0 };
}

/// 소리 빔 감시: 이만큼 크게 난 뒤 (16 비트 표본 크기) · 이만큼 작아지면 조용함 · 이 프레임 수 넘게 조용하면 빔 · 이만큼 지나면 곡 끝으로 보고 버림
const GAP_LOUD: i32 = 1500;
const GAP_QUIET: i32 = 60;
pub const GAP_MIN: u32 = 9;
const GAP_GIVE_UP: u32 = 600;

/// 소리 빔 감시 상태 ([`MidiSynth::gw`])
#[derive(Clone, Copy)]
struct GapWatch {
    /// 크게 난 프레임 수 (조용해지기 전) · 지난 1 초의 가장 큰 소리 · 그 1 초를 세는 프레임
    loud: u32,
    peak_sec: i32,
    sec_n: u32,
    /// 지금 조용한 중이면 그 값
    cur: Option<GapInfo>,
    /// 이번 프레임에 들어온 MIDI 바이트 · 노트 온 · 맡김 길에서 본 것 (1 꺼냄, 2 늦음, 4 쿠션도 빔, 8 조각에 소리 없음)
    bytes: u32,
    note_on: u32,
    take: u8,
    /// 셈 번호
    frame: u32,
}

impl GapWatch {
    const EMPTY: Self = Self { loud: 0, peak_sec: 0, sec_n: 0, cur: None, bytes: 0, note_on: 0, take: 0, frame: 0 };
}

/// 일꾼에 가 있는 동안 전면창이 읽을 GS 음원 값 (읽기 전용 사본)
#[derive(Clone, Copy)]
pub struct GsMirror {
    pub model: &'static str,
    pub ready: bool,
    pub panel: Option<([u8; 20], [u16; 16])>,
    pub voices: Option<u8>,
    pub bits: Option<([u8; crate::gs::GFX_BYTES], (u8, u8))>,
    /// 글자 LCD (JV-1080 2 줄 × 40 글자와 사용자 글꼴, [`crate::gs::GsSynth::char_lcd`]) — 전면창이 열려 있을 때만 (2026-12-13)
    pub clcd: Option<crate::gs::CharLcd>,
    /// CM-32P 가 붙어 있나 (MT-32 탭이 CM-64 가 되는지)
    pub cm: bool,
    /// GS 음원이 SC-55 초기형인가 (전면창 그림 고르기)
    pub sc55_mk1: bool,
    /// GM 인스턴스(= 기계 칸)마다 (목소리 수, 채널 16 막대) — 전면창이 열려 있을 때만 (2026-12-12)
    pub gm: [Option<(u8, [u8; 16])>; crate::mididev::MIDI_DEV_MAX],
    /// GM 인스턴스마다 SoundFont 방식인가 (비트 = 인스턴스 번호)
    pub sf2: u32,
    /// MT-32(Munt) LCD 20 글자 — 전면창이 열려 있을 때만 (2026-12-12)
    pub mt_lcd: Option<[u8; 20]>,
    /// MT-32(Munt) 쓰고 있는 부분음 수 — 전면창 VOICES (전면창이 열려 있을 때만)
    pub mt_voices: Option<u8>,
    /// MT-32(Munt) 파트 1~8·리듬 막대 (울리는 음의 가장 큰 세기)와 MIDI 표시등
    pub mt_meter: Option<([u8; 9], bool)>,
    /// GS 롬 음원 MIDI IN 줄이 버린 메시지 수(켠 뒤 모두)와 줄에 쌓인 바이트 수 — 늘 (가벼움, 2026-12-13 진단)
    pub midi_in: (u32, u32),
    /// 넓은 점 화면 (MV-30 240×64, [`crate::gs::GsSynth::lcd_wide`]): (바뀐 횟수, 그림) — 전면창이 열려 있을 때만. 바뀌지 않았으면 지난 사본의 그림을 그대로 옮긴다 (2026-12-13)
    pub wide: Option<(u32, [u8; crate::gs::WIDE_BYTES])>,
}

impl GsMirror {
    const fn none() -> Self {
        Self { model: "", ready: false, panel: None, voices: None, bits: None, clcd: None, cm: false, sc55_mk1: false, gm: [None; crate::mididev::MIDI_DEV_MAX], sf2: 0, mt_lcd: None, mt_voices: None, mt_meter: None, midi_in: (0, 0), wide: None }
    }
}

impl core::fmt::Debug for GsMirror {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("GsMirror")
    }
}

/// 전면 단추 눌림 판 대기열 (전면창 → GS 음원). 잠금 없는 평범한 고정 배열: 창은 이 코어에서 프레임 사이에만 넣고, 합성은 프레임을 시작할 때 이 코어에서 빼므로 둘이 겹치지 않는다.
/// 가득 차면 마지막 판을 새 판으로 덮어쓴다 (최신 상태가 이기고, 떼는 신호를 잃어 단추가 눌린 채 남는 일이 없다).
#[derive(Clone, Copy)]
pub struct BtnQ {
    m: [u32; BTN_Q],
    n: usize,
    /// 마지막으로 넣은 판 (같은 판을 거듭 넣지 않으려고)
    last: u32,
}

/// 단추 대기열 길이 (프레임당 한 판씩 넣으므로 0.13 초치)
const BTN_Q: usize = 8;

impl core::fmt::Debug for BtnQ {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("BtnQ")
    }
}

impl BtnQ {
    const fn new() -> Self {
        Self { m: [0; BTN_Q], n: 0, last: 0 }
    }

    /// 새 판을 쌓는다. 마지막으로 넣은 판과 같으면 무시 (돌려주는 값: 쌓았나)
    fn push(&mut self, mask: u32) -> bool {
        if mask == self.last {
            return false;
        }
        self.last = mask;
        if self.n < BTN_Q {
            self.m[self.n] = mask;
            self.n += 1;
        } else {
            self.m[BTN_Q - 1] = mask;
        }
        true
    }

    /// 뺐던 판을 맨 앞에 되돌린다 (맡기지 못했을 때). 자리가 없으면 버린다
    fn push_front(&mut self, mask: u32) {
        if self.n < BTN_Q {
            self.m.copy_within(0..self.n, 1);
            self.m[0] = mask;
            self.n += 1;
        }
    }

    /// 맨 앞 판을 뺀다
    fn pop(&mut self) -> Option<u32> {
        if self.n == 0 {
            return None;
        }
        let v = self.m[0];
        self.m.copy_within(1..self.n, 0);
        self.n -= 1;
        Some(v)
    }
}

/// 다음 프레임을 렌더할 때 시각대로 넣을 MIDI 바이트 (GM·SoundFont·SC-55). 껍데기는 프레임을 렌더한 뒤 그 프레임에 MSX 가 보낸 바이트를 넘기므로,
/// 바로 넣으면 다음 프레임 맨 앞에 모두 몰려 리듬이 고르지 않다 — 그래서 프레임 안 시각(48 kHz 표본)과 함께 쌓아 두었다가 렌더를 그 자리에서 끊어 넣는다.
/// 렌더하지 않은 대상의 바이트는 프레임 끝에 차례대로 넣는다. 상태 파일에는 안 들어가고 기계 상태 비교(`Debug`)에도 안 나타난다.
#[derive(Clone, Copy)]
pub struct MidiPend {
    b: [u8; MIDI_PEND],
    off: [u16; MIDI_PEND],
    /// 보낸 시각 (프레임 안 CPU 클록) — MT-32 는 표본이 아니라 이 시각으로 흐름 해석기에 넣는다 ([`mt32_ahead`])
    t: [u32; MIDI_PEND],
    /// 대상: GM 인스턴스 번호, [`PEND_SC55`], [`PEND_MT32`], 넣었으면 [`PEND_DONE`]
    to: [u8; MIDI_PEND],
    n: usize,
}

const MIDI_PEND: usize = 1024;
const PEND_SC55: u8 = 0xFE;
/// 음원이 일꾼에 가 있는 동안(`MidiSynth::away`) MT-32(+CM-32P)에 줄 바이트 — 평소에는 쌓지 않고 바로 넣는다
const PEND_MT32: u8 = 0xFD;
const PEND_DONE: u8 = 0xFF;

impl core::fmt::Debug for MidiPend {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MidiPend")
    }
}

impl MidiPend {
    const fn new() -> Self {
        Self { b: [0; MIDI_PEND], off: [0; MIDI_PEND], t: [0; MIDI_PEND], to: [PEND_DONE; MIDI_PEND], n: 0 }
    }

    /// 다 넘겼다: 비운다
    fn clear(&mut self) {
        self.n = 0;
    }

    /// 쌓기. 가득 차면 false (부른 쪽이 바로 넣음)
    fn push(&mut self, b: u8, t: u32, to: u8) -> bool {
        if self.n >= MIDI_PEND {
            return false;
        }
        self.b[self.n] = b;
        self.t[self.n] = t;
        let off = u64::from(t) * u64::from(msx_types::SAMPLE_RATE_HZ) / msx_types::MSX_CLOCK_HZ;
        self.off[self.n] = off.min(u64::from(u16::MAX)) as u16;
        self.to[self.n] = to;
        self.n += 1;
        true
    }

    fn has(&self, to: u8) -> bool {
        self.to[..self.n].contains(&to)
    }

    /// `src` 의 `k` 번째 바이트를 그대로(시각 자리·대상 포함) 뒤에 붙인다. 가득 차면 false
    fn push_from(&mut self, src: &MidiPend, k: usize) -> bool {
        if self.n >= MIDI_PEND {
            return false;
        }
        let i = self.n;
        self.b[i] = src.b[k];
        self.off[i] = src.off[k];
        self.t[i] = src.t[k];
        self.to[i] = src.to[k];
        self.n += 1;
        true
    }
}

/// 공간 음향과 MT-32 소리 설정 (9.0.23 `fx_on`·`fx_rev`·`fx_cho`·`fx_len`·`mt_real`·`mt_rev` 와 `fx_apply`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MidiFx {
    /// 공간 음향 켜기 (끄면 세기를 모두 100 = 곡 그대로로)
    pub on: bool,
    /// 리버브 세기·코러스 세기·잔향 길이 % (0~200, 100 = 곡 그대로)
    pub rev: i32,
    pub cho: i32,
    pub len: i32,
    /// MT-32 실기 DAC 소리 (구형 MT-32·BlueRidge = 1세대, 그 밖 = 2세대) — 끄면 깨끗하게
    pub real: bool,
    /// MT-32 시작 리버브 (0 롬 기본 · 1 룸 · 2 홀 · 3 플레이트 · 4 탭딜레이)
    pub mt_rev: u8,
}

impl MidiFx {
    /// 9.0.23 시작값 (`fx_on` = 1, 세기 100, 실기 소리 끔, 리버브 곡대로)
    pub const DEFAULT: MidiFx = MidiFx { on: true, rev: 100, cho: 100, len: 100, real: false, mt_rev: 0 };

    /// 값을 범위 안으로 (9.0.23 설정 표 `OPT_CLAMP` 0~200, 리버브 방식 0~4)
    pub fn clamped(mut self) -> Self {
        self.rev = self.rev.clamp(0, 200);
        self.cho = self.cho.clamp(0, 200);
        self.len = self.len.clamp(0, 200);
        self.mt_rev = self.mt_rev.min(4);
        self
    }
}

impl Default for MidiFx {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// MT-32 의 시작·리셋 때 리버브 방식을 깐다 (9.0.23 `mt32w.cpp` `rev_apply`): 시간 5, 레벨 6 의 리버브 SysEx. 0 = 롬 기본이라 안 깖. 곡이 SysEx 로 바꾸면 그대로 따라감.
fn mt32_rev_apply(s: &mut crate::mt32::Synth, mt_rev: u8) {
    if mt_rev == 0 || mt_rev > 4 {
        return;
    }
    let mut m = [0xF0, 0x41, 0x10, 0x16, 0x12, 0x10, 0x00, 0x01, mt_rev - 1, 5, 6, 0, 0xF7];
    let sum = 0x10 + 0x01 + u32::from(m[8]) + u32::from(m[9]) + u32::from(m[10]);
    m[11] = ((128 - (sum % 128)) % 128) as u8;
    s.parse_stream(&m);
}

/// MT-32 의 DAC 입력 방식을 정한다 (9.0.23 `dac_apply`): 실기 소리를 켜면 롬 이름으로 세대를 고르고, 끄면 깨끗하게(NICE)
fn mt32_dac_apply(s: &mut crate::mt32::Synth, real: bool) {
    if !s.is_open() {
        return;
    }
    if real {
        s.set_dac_real_for_loaded_rom();
    } else {
        s.set_dac_input_mode(crate::mt32::DAC_NICE);
    }
}

/// 다른 코어(일꾼)와 함께 하는 일 (구조조정 P6). 껍데기가 일꾼 코어 풀로 구현해 [`Ext::fork`] 에 끼운다 — 이 크레이트는 코어도 스레드도 모른다.
/// 일을 나누든 말든 **결과는 같아야** 한다: 나뉜 두 일은 서로 다른 값만 만진다(아래 쓰는 곳이 그렇게 짠다).
pub trait Fork {
    /// `job` 은 일꾼 코어 하나에서, `main` 은 이 코어에서 **동시에** 하고 둘 다 끝나면 돌아온다. 일꾼이 없으면 차례로 한다.
    /// `slot` 은 쓰는 곳마다 정해진 칸(0 = MIDI 합성, 1 = 영상 화면 변환, 2 = MIDI 합성 둘째) — 같은 칸을 두 곳이 동시에 쓰지 않는다. 칸마다 일꾼이 쓰는 큰 스택이 따로 있다.
    /// `main` 안에서 다른 칸의 `join` 을 또 불러도 된다(겹쳐 부르기 — 칸 0 의 `main` 안에서 칸 2).
    fn join(&self, slot: usize, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut());
    /// 칸 `slot` 이 정말 일꾼에게 일을 넘길 수 있나 (큰 스택을 못 잡은 칸은 거짓 — 그 칸의 `join` 은 이 코어에서 차례로 할 뿐). 기본 참
    fn has_slot(&self, _slot: usize) -> bool {
        true
    }
    /// 지금 한꺼번에 일할 수 있는 코어 수(이 코어 포함). 기본 1 = 혼자
    fn lanes(&self) -> usize {
        1
    }
    /// 음원 한 대 안을 표본마다 둘로 나눌 짝 도우미를 남는 일꾼에 맡긴다 (SC-8850 의 XP 두 칩 — [`crate::gs::GsSynth::par`]).
    /// 도우미는 렌더하는 동안 붙어 기다리며 코어 하나를 잡으므로 일꾼이 남을 때만 부른다. 맡겼으면 `true`. 앞 도우미가 아직 안 나갔으면 `false`. 기본 거짓(혼자)
    fn pair_open(&self) -> bool {
        false
    }
    /// 렌더를 맡은 쪽이 아직 시작도 못 했으면(도우미가 일꾼을 쥐어 못 잡혔을 수 있음) 도우미를 놓아 준다. 기다리지 않는다
    fn pair_rescue(&self) {}
    /// 짝을 닫고 도우미가 나갈 때까지 거둔다 (기다려도 되는 때만 — 되찾기·못 맡겼을 때)
    fn pair_close(&self) {}
    /// `jobs` 를 코어 여럿에 나눠 하나씩 **모두** 돌리고 다 끝나면 돌아온다 (순서·코어는 정해지지 않음 — 서로 다른 값만 만지는 일이어야 한다).
    /// 일꾼의 작은 스택에서 돌 수 있으니 일 하나가 스택을 많이 쓰면 안 된다. 기본은 이 코어에서 차례로
    fn par(&self, jobs: &mut [&mut (dyn FnMut() + Send)]) {
        for j in jobs.iter_mut() {
            j();
        }
    }
    /// 시간 재기 표시 (껍데기 시험판이 늦은 프레임을 나눠 잼): 1 = 소리 섞기 시작, 2 = MIDI 합성 끝(함께 하기 끝), 3 = 소리 섞기 끝. 기본은 아무것도 안 함
    fn mark(&self, _at: u8) {}
    /// **기다리지 않고** `job` 을 일꾼 코어 하나에 맡겨 두고 바로 돌아온다 (MSX 보호: MIDI 음원 계산이 늦어도 MSX 프레임이 기다리지 않게).
    /// 맡겼으면 `true` — 그 뒤 [`Fork::poll`] 이 `true` 를 주거나 [`Fork::cancel`] 이 돌아오기 전에는 `job` 을 옮기거나 만지지 않는다(그동안 `job` 안의 값은 일꾼 것).
    /// 일꾼이 없거나 칸이 차서 못 맡기면 `false`(기본) — 부른 쪽이 옛 길(`join`)로 한다.
    fn spawn(&self, _slot: usize, _job: &mut dyn Job) -> bool {
        false
    }
    /// 맡겨 둔 일(`spawn`)이 끝났나: 끝났으면 `true` 이고 칸이 비었다(다시 맡겨도 됨). 맡긴 일이 없어도 `true`. 기다리지 않는다
    fn poll(&self, _slot: usize) -> bool {
        true
    }
    /// 맡겨 둔 일을 거둔다: 안 잡힌 일은 돌리지 않고 비우고, 하는 중이면 끝나기를 **기다린** 뒤 비운다. 그 일이 실제로 돌았으면 `true`.
    /// 롬을 바꾸거나 설정을 적용하거나 끝낼 때처럼 기다려도 되는 때만 부른다
    fn cancel(&self, _slot: usize) -> bool {
        true
    }
    /// 단조 증가하는 시계 (껍데기 TSC) — MIDI 음원 계산이 프레임 예산의 얼마를 쓰는지 재는 데 쓴다. 0 이면 못 잼(기본)
    fn clock(&self) -> u64 {
        0
    }
    /// [`Fork::clock`] 의 초당 눈금 수 (못 재면 0)
    fn clock_hz(&self) -> u64 {
        0
    }
    /// 일꾼에서 읽을 수 있는 [`Fork::clock`] (맡긴 일이 조각마다 걸린 시간을 잰다). `None` = 못 잼(기본)
    fn clock_fn(&self) -> Option<fn() -> u64> {
        None
    }
    /// 짝 도우미([`Fork::pair_open`])로 지금 붙어 기다리는 일꾼 수 (진단 — 기본 0)
    fn pair_helpers(&self) -> usize {
        0
    }
}

/// 일꾼에 맡겨 두는 일 ([`Fork::spawn`]) — 영상 해독도 쓰므로 정의는 `mmplay` 에
pub use crate::mmplay::Job;

/// [`MidiPipe`] 가 쓰는 [`Fork`] 칸 (0 = MIDI 합성)
const PIPE_SLOT: usize = 0;
/// [`MidiPipe`] 를 나눴을 때 큰 판(MT-32·FM·SoundFont)이 쓰는 칸 (2 = MIDI 합성 둘째). 작은 판(GS)은 [`PIPE_SLOT`]
const PIPE_SLOT_REST: usize = 2;

/// [`Fork`] 의 칸 1 을 영상 화면 변환의 줄 띠 분담([`crate::mp4conv::Duo`])에 쓴다. 칸 0 은 MIDI 합성이 쓰므로(합성이 도는 동안 칸 0 은 바빠 영상이 혼자 하게 됨) 영상은 칸 1 을 따로 가진다.
/// 코어가 셋 이상이면 줄 띠를 코어 수만큼 갈라 [`Fork::par`] 로 한다.
struct ForkDuo<'a>(&'a dyn Fork);

impl crate::mp4conv::Duo for ForkDuo<'_> {
    fn both(&self, job: &mut (dyn FnMut() + Send), main: &mut dyn FnMut()) {
        self.0.join(1, job, main);
    }
    fn lanes(&self) -> usize {
        self.0.lanes()
    }
    fn all(&self, jobs: &mut [&mut (dyn FnMut() + Send)]) {
        self.0.par(jobs);
    }
}

/// [`Fork`] 를 빌려 쥔 칸 (없으면 늘 혼자). `Debug`·상태 저장에는 아무것도 보이지 않는다
#[derive(Clone, Copy, Default)]
pub struct ForkRef<'a>(pub Option<&'a dyn Fork>);

impl core::fmt::Debug for ForkRef<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("ForkRef")
    }
}

/// 한 프레임 MIDI 합성 결과 ([`MidiSynth::render_frame`]) — 섞기는 [`Msx::mix`] 가 합친 뒤에
struct MidiOut {
    /// 기계 틀의 기계들 합(왼쪽·오른쪽)
    ml: [i32; FRAME_MAX],
    mr: [i32; FRAME_MAX],
    /// 기계 틀이 없을 때의 소프트웨어 음원 한 대
    dl: [i32; FRAME_MAX],
    dr: [i32; FRAME_MAX],
    /// 소리를 낸 기계가 있음 (기계 틀)
    any: bool,
    /// 기계 틀이 없고 소프트웨어 음원이 있음 (`dl`·`dr` 에 담김)
    soft: bool,
}

impl MidiOut {
    fn new() -> Self {
        Self { ml: [0; FRAME_MAX], mr: [0; FRAME_MAX], dl: [0; FRAME_MAX], dr: [0; FRAME_MAX], any: false, soft: false }
    }
}

/// MIDI 바이트의 프레임 안 시각(CPU 클록) → MT-32 표본(32 kHz) 수. 껍데기는 프레임을 렌더한 뒤 바이트를 넘기므로 이만큼 뒤에 울리면
/// 다음 프레임의 같은 자리에서 소리가 난다 (늘 한 프레임 늦고, 프레임 안의 간격은 그대로).
fn mt32_ahead(t: u32) -> u32 {
    (u64::from(t) * u64::from(crate::mt32::SAMPLE_RATE) / msx_types::MSX_CLOCK_HZ) as u32
}

impl MidiSynth<'_> {
    /// 이 프레임에 일꾼 코어로 나눌 만큼 무거운 합성이 있나: 롬 음원(SC-55·MT-32)이 쉬지 않고 실제로 렌더할 때만.
    /// (FM·SoundFont 합성은 프레임당 1~2 % 라 코어를 깨우는 값이 더 큼 — 같은 결과, 시간만 다름)
    /// 돌려주는 값은 (GS 계열 롬 음원이 무거운가, MT-32 가 무거운가) — 둘 다 거짓이면 나눌 만한 일이 없다. 둘 다 참이면 서로 다른 일꾼에 나눌 수 있다 ([`Self::split_devs`]).
    fn heavy(&mut self) -> (bool, bool) {
        if self.shed {
            return (false, false);
        }
        let engines: [MidiEngine; crate::mididev::MIDI_DEV_MAX + 1] = match self.midibus.as_deref() {
            Some(b) => core::array::from_fn(|d| if d < b.n && b.dev[d].active { self.midi_dev_eng[d] } else { MidiEngine::None }),
            None => core::array::from_fn(|d| if d == 0 { self.engine() } else { MidiEngine::None }),
        };
        let idle_ok = self.soft_midi_idle;
        let quiet = self.sc_quiet >= SC_IDLE_FRAMES;
        let gs = engines.contains(&MidiEngine::Sc55) && self.sc55.as_deref().is_some_and(|s| s.ready()) && !(idle_ok && quiet);
        // CM-64: PCM 쪽(채널 11~16)만 울려도 무거운 것으로 친다 — 아니면 맡김 길을 떠나 이 코어에서 렌더함 (2026-12-13 점검 26번)
        let cm_busy = self.cm.as_deref().is_some_and(|c| !c.is_idle());
        let mt = engines.contains(&MidiEngine::Mt32) && self.mt32.as_deref_mut().is_some_and(|s| s.is_open() && (!idle_ok || s.is_active() || cm_busy));
        (gs, mt)
    }

    /// 가벼운 GM 음원(FM·SoundFont)을 쓰는 켜진 기계가 있나. 맡김 길이 가벼운 음원도 일꾼에 맡길지 정할 때 쓴다 (2026-12-12).
    fn soft_busy(&self) -> bool {
        if self.shed || self.gm.is_none() {
            return false;
        }
        let Some(b) = self.midibus.as_deref() else { return false };
        (0..b.n.min(crate::mididev::MIDI_DEV_MAX)).any(|d| b.dev[d].active && self.midi_dev_eng[d] == MidiEngine::Gm)
    }

    /// 롬 음원 두 대(GS 계열 + MT-32)를 서로 다른 일꾼에 나눌 수 있는 모양인가: 기계 틀이 있고, 켜진 기계 중 GS 음원을 쓰는 기계와 MT-32 를 쓰는 기계가
    /// **각각 정확히 하나**여야 한다(같은 음원 객체를 두 기계가 나눠 쓰면 렌더 차례가 결과를 바꾸므로 나누지 않음 — `midi_apply` 는 원래 한 대씩만 줌).
    /// 돌려주는 값은 (GS 기계 번호, MT-32 기계 번호). 아니면 `None` = 예전처럼 한 일꾼이 차례로.
    fn split_devs(&self) -> Option<(usize, usize)> {
        let bus = self.midibus.as_deref()?;
        let (mut gs, mut mt) = (None, None);
        for d in 0..bus.n {
            if !bus.dev[d].active {
                continue;
            }
            let slot = match self.midi_dev_eng[d] {
                MidiEngine::Sc55 => &mut gs,
                MidiEngine::Mt32 => &mut mt,
                _ => continue,
            };
            if slot.replace(d).is_some() {
                return None;
            }
        }
        (self.sc55.is_some() && self.mt32.is_some()).then_some((gs?, mt?))
    }

    /// 맡김 길([`MidiPipe`])에서 따로 한 일꾼에 맡길 롬 음원 기계 하나: 켜진 기계 중 GS 를 쓰는 기계가 있으면 그것, 없으면 MT-32 를 쓰는 기계.
    /// 나머지 켜진 기계(MT-32·FM·SoundFont)가 **하나라도** 있어야 나눌 뜻이 있다 (2026-12-12 일꾼 다 쓰기 3단계 — 예전 [`Self::split_devs`] 는 GS + MT-32 일 때만).
    /// 같은 롬 음원을 두 기계가 쓰면(엔진이 하나라 `midi_apply` 가 원래 막음) 나누지 않는다. 돌려주는 값은 (기계 번호, 그 음원).
    fn solo_dev(&self) -> Option<(usize, MidiEngine)> {
        let bus = self.midibus.as_deref()?;
        let (mut gs, mut mt, mut other) = (None, None, false);
        for d in 0..bus.n.min(crate::mididev::MIDI_DEV_MAX) {
            if !bus.dev[d].active {
                continue;
            }
            let slot = match self.midi_dev_eng[d] {
                MidiEngine::Sc55 => &mut gs,
                MidiEngine::Mt32 => &mut mt,
                MidiEngine::Gm => {
                    other = true;
                    continue;
                }
                MidiEngine::None => continue,
            };
            if slot.replace(d).is_some() {
                return None;
            }
        }
        match (gs, mt) {
            (Some(d), m) if self.sc55.is_some() && (m.is_some() || other) => {
                if m.is_some() && self.mt32.is_none() {
                    return None;
                }
                Some((d, MidiEngine::Sc55))
            }
            (None, Some(d)) if self.mt32.is_some() && other => Some((d, MidiEngine::Mt32)),
            _ => None,
        }
    }

    /// 프레임 맨 앞(일꾼에 합성기를 빌려 주기 전, 이 코어)에서 단추 눌림 판 하나를 GS 음원에 넣는다. 대기열이 비어 있으면(단추를 안 누름) 아무것도 안 한다.
    /// 판을 넣은 프레임은 "조용함" 표시를 지워 합성을 건너뛰지 않게 한다 (한가해 건너뛰면 펌웨어가 단추를 못 봐 LCD 가 안 바뀜).
    fn btn_apply(&mut self) {
        self.mt_btn_apply();
        let Some(m) = self.btn.pop() else { return };
        if let Some(s) = self.sc55.as_deref_mut() {
            s.set_buttons(m);
        }
        self.sc_quiet = 0;
    }

    /// MT-32 앞면 단추 판 하나를 넣는다 — 음원이 이 코어에 있을 때 (프레임 경계)
    fn mt_btn_apply(&mut self) {
        let m = if self.mt32.is_some() { self.mt_btn.pop() } else { None };
        self.mt_panel(m);
    }

    /// MT-32 에 단추 판 `m` 을 넣고 전면창 값(LCD·목소리·막대)을 받아 둔다. 음원을 쥔 쪽(이 코어 또는 일꾼)에서
    fn mt_panel(&mut self, m: Option<u32>) {
        if let Some(s) = self.mt32.as_deref_mut() {
            if let Some(m) = m {
                s.set_panel_buttons(m);
            }
            // 전면창이 열려 있으면 LCD 글을 받아 둔다 (가벼움: 20 글자)
            if self.want_mirror {
                let lcd = s.panel_lcd_led();
                self.mt_lcd = lcd.map(|(t, _)| t);
                self.mt_meter = lcd.map(|(_, led)| (s.panel_levels(), led));
                self.mt_voices = s.panel_voices();
            } else {
                (self.mt_lcd, self.mt_voices, self.mt_meter) = (None, None, None);
            }
        } else {
            (self.mt_lcd, self.mt_voices, self.mt_meter) = (None, None, None);
        }
    }

    /// 쌓아 둔 바이트 `k` 를 넣는다
    fn pend_apply(&mut self, k: usize) {
        let (b, to) = (self.pend.b[k], self.pend.to[k]);
        self.pend.to[k] = PEND_DONE;
        match to {
            PEND_DONE => {}
            PEND_SC55 => {
                if let Some(s) = self.sc55.as_deref_mut() {
                    s.midi(b);
                }
            }
            PEND_MT32 => {
                // 일꾼에 가 있는 동안 쌓인 MT-32 바이트: 평소 `midi_feed` 가 바로 하는 것과 같이 보낸 시각 자리로 흐름 해석기에 (+ CM-32P)
                let ahead = mt32_ahead(self.pend.t[k]);
                if let Some(s) = self.mt32.as_deref_mut() {
                    s.parse_stream_at(&[b], ahead);
                }
                if let Some(c) = self.cm.as_deref_mut() {
                    let _ = c.midi_in(b);
                }
            }
            i => {
                if let Some(g) = self.gm.as_deref_mut() {
                    g.midi(usize::from(i), b);
                }
            }
        }
    }

    /// 대상 `to` 를 `l`·`r` 길이만큼 렌더하되, 쌓아 둔 그 대상의 바이트를 시각 자리에서 끊어 넣는다
    fn render_timed(&mut self, to: u8, l: &mut [i32], r: &mut [i32]) {
        let n = l.len().min(r.len());
        let mut pos = 0;
        for k in 0..self.pend.n {
            if self.pend.to[k] != to {
                continue;
            }
            let off = usize::from(self.pend.off[k]).min(n);
            if off > pos {
                self.render_part(to, &mut l[pos..off], &mut r[pos..off]);
                pos = off;
            }
            self.pend_apply(k);
        }
        if pos < n {
            self.render_part(to, &mut l[pos..n], &mut r[pos..n]);
        }
    }

    fn render_part(&mut self, to: u8, l: &mut [i32], r: &mut [i32]) {
        if to == PEND_SC55 {
            if let Some(s) = self.sc55.as_deref_mut() {
                s.render(l, r);
            }
        } else if let Some(g) = self.gm.as_deref_mut() {
            g.render(usize::from(to), l, r);
        }
    }

    /// 프레임 끝: 렌더하지 않은 대상에 남은 바이트를 차례대로 넣고 비운다
    fn pend_flush(&mut self) {
        for k in 0..self.pend.n {
            self.pend_apply(k);
        }
        self.pend.clear();
    }

    /// 지금 소리를 내는 소프트웨어 MIDI 음원 ([`Msx::midi_engine`])
    fn engine(&self) -> MidiEngine {
        use crate::gmsynth::GmMode;
        match self.midi_synth {
            GmMode::Off => MidiEngine::None,
            GmMode::Mt32 if self.mt32.as_deref().is_some_and(|s| s.is_open()) => MidiEngine::Mt32,
            GmMode::Sc55 if self.sc55.as_deref().is_some_and(|s| s.ready()) => MidiEngine::Sc55,
            _ if self.gm.is_some() => MidiEngine::Gm,
            _ => MidiEngine::None,
        }
    }

    /// 롬 음원을 프레임 끝까지 렌더해 좌우에 담는다 (`dl.len()` 표본). 한가하면 건너뜀(0). 렌더했으면 true.
    fn render_rom_engine(&mut self, eng: MidiEngine, dl: &mut [i32], dr: &mut [i32]) -> bool {
        let n = dl.len();
        if self.shed {
            self.pend_flush(); // 소리는 껐지만 쌓인 바이트는 비워 둔다 (가득 차지 않게)
            return false;
        }
        match eng {
            MidiEngine::Mt32 => {
                // 일꾼에 가 있는 동안 쌓인 MT-32 바이트를 먼저 (평소에는 쌓지 않아 아무 일도 없음)
                for k in 0..self.pend.n {
                    if self.pend.to[k] == PEND_MT32 {
                        self.pend_apply(k);
                    }
                }
                let Some(s) = self.mt32.as_deref_mut() else { return false };
                let cm_idle = self.cm.as_deref().is_none_or(|c| c.is_idle());
                if self.soft_midi_idle && !s.is_active() && cm_idle {
                    self.midi_idle_frames += 1;
                    return false;
                }
                let mut buf = [0i16; FRAME_MAX * 2];
                s.render(&mut buf[..n * 2]);
                // CM-64: CM-32P(32 kHz)의 소리를 48 kHz 로 바꿔 더함 — MT-32 는 아날로그 정확 모드라 48 kHz 로 나옴
                if let (Some(c), Some(w)) = (self.cm.as_deref_mut(), self.cm_waves) {
                    for f in buf[..n * 2].as_chunks_mut::<2>().0.iter_mut() {
                        let (l, r) = c.render_48k(w);
                        f[0] = f[0].saturating_add(l.clamp(-32768, 32767) as i16);
                        f[1] = f[1].saturating_add(r.clamp(-32768, 32767) as i16);
                    }
                }
                for i in 0..n {
                    dl[i] = i32::from(buf[2 * i]);
                    dr[i] = i32::from(buf[2 * i + 1]);
                }
                self.midi_rendered += n as u64;
                true
            }
            MidiEngine::Sc55 => {
                if self.sc55.is_none() {
                    return false;
                }
                if self.soft_midi_idle && self.sc_quiet >= SC_IDLE_FRAMES && !self.pend.has(PEND_SC55) {
                    self.midi_idle_frames += 1;
                    return false;
                }
                self.render_timed(PEND_SC55, dl, dr);
                let peak = dl.iter().chain(dr.iter()).map(|x| x.abs()).max().unwrap_or(0);
                self.sc_quiet = if peak <= SC_QUIET_PEAK { self.sc_quiet.saturating_add(1) } else { 0 };
                self.midi_rendered += n as u64;
                true
            }
            _ => false,
        }
    }

    /// 한 프레임 분량(`n` 표본)의 MIDI 소리를 만든다 (9.0.23 `midi_mix_job`의 합성 부분): 기계 틀이 있으면 기계마다 음량·좌우·끄기를 거친 합 → `ml`·`mr`,
    /// 기계 틀이 없으면 소프트웨어 음원 한 대를 `dl`·`dr` 에. (9.0.23 의 GT 기본 음원은 뺌 — GT 에는 내장 MIDI 음원이 없음)
    /// 합성기 상태(`self`)와 결과(`o`)만 만지므로 다른 코어에서 돌려도 된다.
    fn render_frame(&mut self, n: usize, o: &mut MidiOut) {
        self.render_frame_inner(n, o);
        self.pend_flush();
    }

    fn render_frame_inner(&mut self, n: usize, o: &mut MidiOut) {
        use crate::gmsynth::{GM_INST_SOLO, GmMode};
        let n = n.min(FRAME_MAX);
        if self.midibus.is_none() {
            // 기계 틀이 없을 때: 소프트웨어 MIDI 음원(GM FM) 한 대(`GM_INST_SOLO`): 이번 프레임 분량을 만들어 둠
            let eng = self.engine();
            if eng != MidiEngine::None {
                match eng {
                    MidiEngine::Gm => {
                        if self.gm.is_some() {
                            self.render_timed(GM_INST_SOLO as u8, &mut o.dl[..n], &mut o.dr[..n]);
                        }
                    }
                    _ => {
                        let (dl, dr) = (&mut o.dl[..n], &mut o.dr[..n]);
                        self.render_rom_engine(eng, dl, dr);
                    }
                }
                // 크기 맞춤 ([`crate::level`] — 기계 틀이 있을 때의 `mix_dev_to` 와 같은 배수)
                let q = self.solo_lvl;
                if q != crate::level::LEVEL_ONE {
                    for x in o.dl[..n].iter_mut().chain(o.dr[..n].iter_mut()) {
                        *x = crate::level::apply(*x, q);
                    }
                }
                o.soft = true;
            }
            return;
        }
        let (mut tl, mut tr) = ([0i32; FRAME_MAX], [0i32; FRAME_MAX]);
        let nd = self.midibus.as_deref().map_or(0, |b| b.n);
        for d in 0..nd {
            let Some(dv) = self.midibus.as_deref_mut().map(|b| &mut b.dev[d]) else { break };
            dv.lvl = 0;
            let (active, g, p) = (dv.active, if dv.mute { 0 } else { i32::from(dv.vol) }, i32::from(dv.pan));
            let eng = self.midi_dev_eng[d];
            if !active || eng == MidiEngine::None {
                continue;
            }
            tl[..n].fill(0);
            tr[..n].fill(0);
            let ok = match eng {
                MidiEngine::Gm => match self.gm.as_deref() {
                    Some(gm) if gm.mode(d) != GmMode::Off => {
                        self.render_timed(d as u8, &mut tl[..n], &mut tr[..n]);
                        true
                    }
                    _ => false,
                },
                e => self.render_rom_engine(e, &mut tl[..n], &mut tr[..n]),
            };
            if !ok {
                continue;
            }
            self.mix_dev(d, n, (g, p), (&tl[..n], &tr[..n]), o);
        }
    }

    /// 기계 `d` 가 렌더한 소리 `t`(왼쪽·오른쪽)에 음량 `g`·좌우 `p` 를 곱해 기계 합(`o.ml`·`o.mr`)에 더하고 계기(`lvl`)를 정한다.
    /// 정수 더하기라 기계마다 더하는 차례가 결과를 바꾸지 않는다.
    fn mix_dev(&mut self, d: usize, n: usize, gp: (i32, i32), t: (&[i32], &[i32]), o: &mut MidiOut) {
        self.mix_dev_to(d, n, gp, t, (&mut o.ml, &mut o.mr));
        o.any = true;
    }

    /// [`Self::mix_dev`] 의 계산: 기계 `d` 의 소리에 크기 맞춤(`dev_lvl`, [`crate::level`] 표 — GAIN 0 dB 에서 모든 기기가 같은 크기)을 곱해 ±32767 에서 자르고,
    /// 음량·좌우를 곱해 `(ml, mr)` 에 더하고 막대 값을 적는다 (쿠션 조각에도 같은 계산). 크기 맞춤이 1 배(SC-55mkII 등)면 예전과 비트까지 같다
    fn mix_dev_to(&mut self, d: usize, n: usize, (g, p): (i32, i32), (tl, tr): (&[i32], &[i32]), (ml, mr): (&mut [i32], &mut [i32])) {
        let gl = g * (100 - p.max(0)) / 100;
        let gr = g * (100 + p.min(0)) / 100;
        let q = self.dev_lvl.get(d).copied().unwrap_or(crate::level::LEVEL_ONE);
        let lm = |x: i32| if q == crate::level::LEVEL_ONE { x } else { crate::level::apply(x, q) };
        let mut lv = 0u32;
        for i in 0..n {
            let (l, r) = (lm(tl[i]) * gl / 100, lm(tr[i]) * gr / 100);
            ml[i] += l;
            mr[i] += r;
            lv = lv.max(((l + r) / 2).unsigned_abs());
        }
        if let Some(b) = self.midibus.as_deref_mut() {
            b.dev[d].lvl = lv.min(65535) as u16;
        }
    }

    /// 기계 틀 쪽 "가벼운" 몫: FM·SoundFont 기계들 (`gm` 객체 하나를 쓰므로 한 덩어리). [`Self::render_frame_inner`] 의 해당 부분과 같은 계산.
    /// `gp[d]` = 기계 d 의 (음량, 좌우) — 미리 읽어 둔 값. 롬 음원 기계(SC·MT-32)는 건너뛴다.
    fn render_gm_stage(&mut self, n: usize, gp: &[(i32, i32)], o: &mut MidiOut) {
        use crate::gmsynth::GmMode;
        let (mut tl, mut tr) = ([0i32; FRAME_MAX], [0i32; FRAME_MAX]);
        let nd = self.midibus.as_deref().map_or(0, |b| b.n);
        for d in 0..nd {
            let active = self.midibus.as_deref().is_some_and(|b| b.dev[d].active);
            if !active || self.midi_dev_eng[d] != MidiEngine::Gm {
                continue;
            }
            tl[..n].fill(0);
            tr[..n].fill(0);
            match self.gm.as_deref() {
                Some(gm) if gm.mode(d) != GmMode::Off => self.render_timed(d as u8, &mut tl[..n], &mut tr[..n]),
                _ => continue,
            }
            self.mix_dev(d, n, gp[d], (&tl[..n], &tr[..n]), o);
        }
    }

    /// [`Self::render_frame`] 과 같은 소리를, 롬 음원 두 대(GS 기계 `dg` · MT-32 기계 `dm`, [`Self::split_devs`])를 서로 다른 일꾼에 나눠 만든다:
    /// 칸 0 의 일꾼 = GS 음원, 칸 2 의 일꾼 = MT-32(+CM-32P) 다음에 FM 기계들, 이 코어 = `rest`(다른 음원 섞기).
    /// 음원 객체마다 자기 조각(`take_unit`)을 쥐고 서로 다른 값만 만지며, 끝난 뒤 기계 번호 차례대로 같은 계산(`mix_dev`)으로 더하므로
    /// 결과는 [`Self::render_frame`] 과 비트까지 같다. 일꾼이 그 일을 못 잡으면 `Fork::join` 규칙대로 이 코어가 차례로 한다.
    fn render_frame_split(&mut self, n: usize, o: &mut MidiOut, (dg, dm): (usize, usize), f: &dyn Fork, rest: &mut dyn FnMut()) {
        let n = n.min(FRAME_MAX);
        let nd = self.midibus.as_deref().map_or(0, |b| b.n);
        // 기계마다 (음량, 좌우)를 미리 읽고 계기를 0 으로 (`render_frame_inner` 가 기계마다 하는 일)
        let mut gp = [(0i32, 0i32); crate::mididev::MIDI_DEV_MAX];
        if let Some(b) = self.midibus.as_deref_mut() {
            for d in 0..nd {
                let dv = &mut b.dev[d];
                dv.lvl = 0;
                gp[d] = (if dv.mute { 0 } else { i32::from(dv.vol) }, i32::from(dv.pan));
            }
        }
        let mut gs = self.take_unit(MidiEngine::Sc55);
        let mut mt = self.take_unit(MidiEngine::Mt32);
        let (mut gl, mut gr) = ([0i32; FRAME_MAX], [0i32; FRAME_MAX]);
        let (mut ml, mut mr) = ([0i32; FRAME_MAX], [0i32; FRAME_MAX]);
        let (mut gs_ok, mut mt_ok) = (false, false);
        {
            let mut job_gs = || gs_ok = gs.render_rom_engine(MidiEngine::Sc55, &mut gl[..n], &mut gr[..n]);
            let mut job_mt = || {
                mt_ok = mt.render_rom_engine(MidiEngine::Mt32, &mut ml[..n], &mut mr[..n]);
                self.render_gm_stage(n, &gp, o);
            };
            f.join(0, &mut job_gs, &mut || f.join(2, &mut job_mt, rest));
        }
        self.put_unit(MidiEngine::Sc55, gs);
        self.put_unit(MidiEngine::Mt32, mt);
        // 롬 음원 기계들의 몫을 더한다 (소리를 안 낸 — 한가해서 건너뛴 — 기계는 건너뜀)
        let (bl, br) = ((&gl[..n], &gr[..n]), (&ml[..n], &mr[..n]));
        for (d, ok, t) in [(dg, gs_ok, bl), (dm, mt_ok, br)] {
            if ok {
                self.mix_dev(d, n, gp[d], t, o);
            }
        }
        self.pend_flush();
    }

    /// 기계마다 소리 크기 맞춤 배수(`dev_lvl`·`solo_lvl`)를 지금 음원으로 다시 정한다 ([`crate::level`] 표 한 곳).
    /// 음원이 이 코어에 있을 때(음원을 꽂거나 빼거나 기계마다 음원을 정한 뒤) 부른다
    fn level_refresh(&mut self) {
        use crate::gmsynth::{GM_INST_SOLO, GmMode};
        use crate::level::{LEVEL_ONE, LevelKind, level_q12};
        let of = |s: &Self, eng: MidiEngine, inst: usize| -> i32 {
            let k = match eng {
                MidiEngine::None => None,
                MidiEngine::Sc55 => s.sc55.as_deref().map(|g| g.level_kind()),
                MidiEngine::Mt32 => s.mt32.as_deref().map(|m| {
                    if s.cm.is_some() {
                        LevelKind::Cm64
                    } else if m.control_rom_name().contains("cm32l") {
                        LevelKind::Cm32l
                    } else {
                        LevelKind::Mt32
                    }
                }),
                MidiEngine::Gm => match s.gm.as_deref().map(|g| g.mode(inst)) {
                    Some(GmMode::Sf2) => Some(LevelKind::GmSf),
                    Some(GmMode::Off) | None => None,
                    Some(_) => Some(LevelKind::GmFm),
                },
            };
            k.map_or(LEVEL_ONE, level_q12)
        };
        for d in 0..crate::mididev::MIDI_DEV_MAX {
            self.dev_lvl[d] = of(self, self.midi_dev_eng[d], d);
        }
        self.solo_lvl = of(self, self.engine(), GM_INST_SOLO);
    }

    /// 쓰지 않는 자리 채우개 (일꾼에 합성기를 빌려 주는 동안 `Ext::synth` 자리에 둠 — 그 사이 아무도 읽지 않는다)
    const fn placeholder() -> Self {
        Self {
            gm: None,
            mt32: None,
            sc55: None,
            cm: None,
            cm_waves: None,
            midi_synth: crate::gmsynth::GmMode::Off,
            jack_off: 0,
            midibus: None,
            midi_dev_eng: [MidiEngine::None; crate::mididev::MIDI_DEV_MAX],
            lines: linemix::LineMidi::new(),
            soft_midi_idle: true,
            midi_rendered: 0,
            midi_idle_frames: 0,
            sc_quiet: 0,
            midi_wait: false,
            fx: MidiFx::DEFAULT,
            pend: MidiPend::new(),
            btn: BtnQ::new(),
            mt_btn: BtnQ::new(),
            mt_lcd: None,
            mt_voices: None,
            mt_meter: None,
            pipe: None,
            away: false,
            mirror: GsMirror::none(),
            want_mirror: false,
            gw: GapWatch::EMPTY,
            pipe_stat: PipeStat { launched: 0, late: 0, dropped: 0, max_ticks: 0, busy_ticks: 0, timed: 0, helpers: 0, shed: 0, cushion: 0, paired: 0, inline: 0, synth_dropped: 0, backlog: 0, under: 0, skipped: 0, too_slow: 0, gaps: 0, gap: GapInfo::EMPTY },
                    uart_fed: 0,
            shed: false,
            cost: 0,
            over: 0,
            cush_want: CUSH_MSX,
            slow_win: 0,
            slow_under: 0,
            slow_told: false,
            fast: false,
            primed: false,
            in_drop_seen: 0,
            dev_lvl: [crate::level::LEVEL_ONE; crate::mididev::MIDI_DEV_MAX],
            solo_lvl: crate::level::LEVEL_ONE,
        }
    }
}

impl<'a> MidiSynth<'a> {
    /// 롬 음원 한 대(`eng`)만 쥔 조각을 떼어 낸다 — 그 음원 객체와 딸린 값(SC: 쌓아 둔 바이트 사본·조용한 프레임 수, MT-32: CM-32P)만 옮기고
    /// 나머지는 비워 둔 `MidiSynth`. 조각에서 [`Self::render_rom_engine`] 을 부르면 `self` 에서 부른 것과 똑같이 돌고, 다 쓰면 [`Self::put_unit`] 으로 되돌린다.
    fn take_unit(&mut self, eng: MidiEngine) -> MidiSynth<'a> {
        let mut u = MidiSynth::placeholder();
        u.soft_midi_idle = self.soft_midi_idle;
        match eng {
            MidiEngine::Sc55 => {
                u.sc55 = self.sc55.take();
                u.sc_quiet = self.sc_quiet;
                u.pend = self.pend; // 사본: 조각은 자기 몫(SC 대상) 바이트만 넣고, 넣은 표시만 되돌려 줌
            }
            MidiEngine::Mt32 => {
                u.mt32 = self.mt32.take();
                u.cm = self.cm.take();
                u.cm_waves = self.cm_waves;
            }
            _ => {}
        }
        u
    }

    /// [`Self::take_unit`] 으로 뗀 조각을 되돌린다: 음원 객체, SC 의 조용한 프레임 수, 조각이 넣은 바이트 표시(`PEND_DONE`), 진단 세는 값.
    fn put_unit(&mut self, eng: MidiEngine, u: MidiSynth<'a>) {
        match eng {
            MidiEngine::Sc55 => {
                self.sc55 = u.sc55;
                self.sc_quiet = u.sc_quiet;
                for k in 0..self.pend.n {
                    if self.pend.to[k] == PEND_SC55 {
                        self.pend.to[k] = u.pend.to[k];
                    }
                }
            }
            MidiEngine::Mt32 => {
                self.mt32 = u.mt32;
                self.cm = u.cm;
            }
            _ => {}
        }
        self.midi_rendered += u.midi_rendered;
        self.midi_idle_frames += u.midi_idle_frames;
    }
}

/// **MSX 보호**: MIDI 음원 계산을 일꾼 코어에 맡겨 **화면 프레임 박자와 떼어** 돌린다 ([`Fork::spawn`]). MSX 프레임은 음원을 절대 기다리지 않는다
/// (CLAUDE.md 1·2번: MSX 가 멈추지 않고, 소리가 끊기지 않음).
///
/// * 메인(이 코어)은 프레임마다 **입력 줄**에 한 칸 넣는다: 표본 수, 그 프레임에 쌓인 시각 붙은 바이트, 단추 판.
/// * 일꾼은 입력이 있고 **소리 줄**에 자리가 있는 동안 계속 만든다: 한 칸 꺼내 그 표본 수만큼 렌더하고, 소리(기계별)와 그 뒤의 전면창 사본·세는 값을 내놓는다.
///   입력이 비거나 소리 줄이 차면 일을 마쳐 코어를 돌려준다. 메인은 다음 프레임에 다시 맡긴다.
/// * 메인은 프레임마다 소리 줄에서 조각 하나를 꺼내 음량·좌우를 거쳐 섞는다 — **일이 아직 돌고 있어도** 꺼낸다. 처음에는 쿠션 깊이만큼 쌓인 뒤 튼다.
///   비었으면 그 프레임은 건너뛰고 늦게 이어 나간다(표본을 0 으로 바꾸거나 버리지 않음). 조용할 때 깊이보다 많이 쌓였으면 하나 버려 지연을 줄인다.
///
/// 음원 객체는 맡김 길에 있는 동안 계속 일꾼 쪽 묶음에 있다. 음원을 직접 만져야 하는 곳(롬 바꾸기·설정 적용·저장 …)은 [`Msx::midi_home`] 으로 먼저 거둔다
/// (지금 만드는 조각 하나만 끝나면 돌아온다). 롬 음원이 한가해지면 맡김 길을 스스로 떠난다.
///
/// 롬 음원 한 대와 다른 기계가 함께 꽂혀 있고 코어가 셋 이상이면 둘로 나눠 **서로 다른 일꾼**에 맡긴다:
/// 칸 0 = 롬 음원 한 대(작은 판 — GS, 없으면 MT-32), 칸 2 = 나머지(큰 판). 두 판은 서로 다른 음원 객체만 쥐고 입력 줄·소리 줄도 따로라
/// 한 일꾼이 차례로 한 것과 비트까지 같다(합치기는 정수 더하기). 나누지 않으면 큰 판이 칸 0 에서 모두.
///
/// 이 값과 줄([`MidiLink`])은 껍데기가 따로 잡아 빌려 준다([`enable_midipipe`]). 일꾼이 쥔 동안 옮기면 안 되므로 `&'a mut` 로 한 자리에 고정해 둔다.
pub struct MidiPipe<'a> {
    /// 큰 판: 나누지 않으면 모든 음원(칸 0), 나누면 롬 음원 한 대를 뺀 나머지(칸 2)
    a: PipeA<'a>,
    /// 작은 판 (칸 0): 나눌 때만 롬 음원 한 대 (GS, 없으면 MT-32)
    solo: PipeSolo<'a>,
    /// 큰 판의 입력 줄(쓰는 쪽)·소리 줄(읽는 쪽)
    in_a: SlotTx<'a, PipeIn, IN_N>,
    out_a: SlotRx<'a, OutA, OUT_N>,
    /// 작은 판의 입력 줄·소리 줄
    in_b: SlotTx<'a, PipeIn, IN_N>,
    out_b: SlotRx<'a, OutB, OUT_N>,
    /// 거두기: 참이면 일꾼은 지금 조각만 끝내고 나온다
    stop: &'a AtomicBool,
    /// 이번에 나눴으면 작은 판의 기계 번호와 그 음원
    split: Option<usize>,
    solo_eng: MidiEngine,
    /// 마지막으로 꺼낸 조각: 음원에 할 일이 남아 있나 (거짓이 이어지면 맡김 길을 떠남)
    busy: bool,
    /// 마지막으로 꺼낸 조각: GS 음원이 쉬지 않나 (짝 도우미를 붙일지)
    gs_busy: bool,
    /// GS 음원이 안 나누기(짝 도우미)를 할 수 있나 (맡길 때 봄)
    gs_par: bool,
    /// 바이트·단추 없이 넣은 입력 칸이 이어진 수 (줄에 남은 것이 모두 그런 칸인지 알려고)
    quiet_in: usize,
    /// 맨 앞 소리 조각에서 이미 쓴 표본 수
    off: usize,
}

/// 프레임과 조각의 길이가 이만큼까지 다르면 같은 것으로 본다 (800·801 표본)
const CHUNK_SLACK: usize = 16;

/// 맡김 길의 입력 줄·소리 줄 ([`MidiPipe::new`] 가 손잡이로 나눠 쥔다). 칸 하나가 커서 껍데기가 따로 잡는다
pub struct MidiLink {
    in_a: SlotRing<PipeIn, IN_N>,
    out_a: SlotRing<OutA, OUT_N>,
    in_b: SlotRing<PipeIn, IN_N>,
    out_b: SlotRing<OutB, OUT_N>,
    stop: AtomicBool,
}

impl MidiLink {
    pub const fn new() -> Self {
        Self {
            in_a: SlotRing::new([const { PipeIn::EMPTY }; IN_N]),
            out_a: SlotRing::new([const { OutA::EMPTY }; OUT_N]),
            in_b: SlotRing::new([const { PipeIn::EMPTY }; IN_N]),
            out_b: SlotRing::new([const { OutB::EMPTY }; OUT_N]),
            stop: AtomicBool::new(false),
        }
    }
}

impl Default for MidiLink {
    fn default() -> Self {
        Self::new()
    }
}

impl core::fmt::Debug for MidiLink {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MidiLink")
    }
}

/// 입력 줄 한 칸 = 한 프레임
struct PipeIn {
    n: usize,
    /// 이 프레임까지 쌓인 바이트 (이 판의 음원 것만)
    pend: MidiPend,
    /// 전면창 GS 단추 판·MT-32 단추 판 (그 음원을 쥔 판이 쓴다)
    btn: Option<u32>,
    mt_btn: Option<u32>,
    nd: usize,
    active: [bool; crate::mididev::MIDI_DEV_MAX],
    eng: [MidiEngine; crate::mididev::MIDI_DEV_MAX],
    mirror: bool,
    idle_ok: bool,
}

impl PipeIn {
    const EMPTY: Self = Self {
        n: 0,
        pend: MidiPend::new(),
        btn: None,
        mt_btn: None,
        nd: 0,
        active: [false; crate::mididev::MIDI_DEV_MAX],
        eng: [MidiEngine::None; crate::mididev::MIDI_DEV_MAX],
        mirror: false,
        idle_ok: true,
    };
}

/// 조각과 함께 돌려주는 값 (음원이 일꾼에 있는 동안 메인이 읽는 것은 이것뿐)
struct LaneInfo {
    /// 이 조각 뒤의 전면창 사본
    mirror: GsMirror,
    sc_quiet: u32,
    /// GS 음원이 쉬지 않나 / 이 판의 음원에 할 일이 있나
    gs_busy: bool,
    busy: bool,
    /// 이 조각을 만든 시간 ([`Fork::clock`] 눈금, 0 = 못 잼)
    ticks: u64,
    /// 진단: 만든 표본 수·한가해 건너뛴 프레임 수 (이 조각 몫)
    rendered: u64,
    idle: u64,
}

impl LaneInfo {
    const EMPTY: Self = Self { mirror: GsMirror::none(), sc_quiet: 0, gs_busy: false, busy: false, ticks: 0, rendered: 0, idle: 0 };
}

/// 큰 판의 소리 줄 한 칸: 기계마다 렌더한 소리
struct OutA {
    n: usize,
    ok: [bool; crate::mididev::MIDI_DEV_MAX],
    l: [[i32; FRAME_MAX]; crate::mididev::MIDI_DEV_MAX],
    r: [[i32; FRAME_MAX]; crate::mididev::MIDI_DEV_MAX],
    info: LaneInfo,
}

impl OutA {
    const EMPTY: Self = Self {
        n: 0,
        ok: [false; crate::mididev::MIDI_DEV_MAX],
        l: [[0; FRAME_MAX]; crate::mididev::MIDI_DEV_MAX],
        r: [[0; FRAME_MAX]; crate::mididev::MIDI_DEV_MAX],
        info: LaneInfo::EMPTY,
    };
}

/// 작은 판의 소리 줄 한 칸: 롬 음원 한 대
struct OutB {
    n: usize,
    ok: bool,
    l: [i32; FRAME_MAX],
    r: [i32; FRAME_MAX],
    info: LaneInfo,
}

impl OutB {
    const EMPTY: Self = Self { n: 0, ok: false, l: [0; FRAME_MAX], r: [0; FRAME_MAX], info: LaneInfo::EMPTY };
}

/// [`MidiPipe`] 의 큰 판
struct PipeA<'a> {
    /// 일꾼에 간 동안 음원 객체를 쥐는 합성 묶음 (기계 틀은 없다 — 틀은 MSX 쪽에 남음)
    unit: MidiSynth<'a>,
    rx: SlotRx<'a, PipeIn, IN_N>,
    tx: SlotTx<'a, OutA, OUT_N>,
    stop: &'a AtomicBool,
    clock: Option<fn() -> u64>,
}

/// [`MidiPipe`] 의 작은 판: 롬 음원 한 대(`eng`)만
struct PipeSolo<'a> {
    unit: MidiSynth<'a>,
    /// 이 판이 쥔 음원 ([`MidiEngine::Sc55`] 또는 [`MidiEngine::Mt32`])
    eng: MidiEngine,
    rx: SlotRx<'a, PipeIn, IN_N>,
    tx: SlotTx<'a, OutB, OUT_N>,
    stop: &'a AtomicBool,
    clock: Option<fn() -> u64>,
}

impl<'a> MidiPipe<'a> {
    pub fn new(link: &'a mut MidiLink) -> Self {
        let MidiLink { in_a, out_a, in_b, out_b, stop } = link;
        let (in_a, rx_a) = in_a.split();
        let (tx_a, out_a) = out_a.split();
        let (in_b, rx_b) = in_b.split();
        let (tx_b, out_b) = out_b.split();
        stop.store(false, Ordering::Release);
        let stop: &'a AtomicBool = stop;
        Self {
            a: PipeA { unit: MidiSynth::placeholder(), rx: rx_a, tx: tx_a, stop, clock: None },
            solo: PipeSolo { unit: MidiSynth::placeholder(), eng: MidiEngine::None, rx: rx_b, tx: tx_b, stop, clock: None },
            in_a,
            out_a,
            in_b,
            out_b,
            stop,
            split: None,
            solo_eng: MidiEngine::None,
            busy: false,
            gs_busy: false,
            gs_par: false,
            quiet_in: 0,
            off: 0,
        }
    }
}

impl core::fmt::Debug for MidiPipe<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("MidiPipe")
    }
}

/// 시험 전용: 일꾼이 느린 것을 흉내 내려고, 이번 맡김에서 만들 조각 수를 막는다
#[inline]
fn chunk_limit(_done: usize) -> bool {
    false
}

impl Job for PipeA<'_> {
    /// 일꾼 코어에서: 입력이 있고 소리 줄에 자리가 있는 동안 조각을 만든다. 켜진 기계마다 음원을 렌더해 기계 칸에 담는다
    /// ([`MidiSynth::render_frame_inner`] 의 기계 틀 길과 같은 계산 — 합치기만 MSX 쪽이 한다)
    fn run(&mut self) {
        use crate::gmsynth::GmMode;
        // GS 음원을 쥐었고 짝 도우미가 붙어 있으면 이 일 동안만 함께 (`PipeSolo::run` 과 같음)
        let par = self.unit.sc55.as_deref().and_then(|s| s.par());
        if let Some(p) = par {
            p.begin();
        }
        let mut done = 0;
        while !self.stop.load(Ordering::Acquire) {
            let (Some(inp), Some(out)) = (self.rx.front(), self.tx.slot()) else { break };
            if chunk_limit(done) {
                break;
            }
            let t0 = self.clock.map(|c| c());
            let u = &mut self.unit;
            u.lane_start(inp);
            let n = inp.n.min(FRAME_MAX);
            out.n = n;
            out.ok = [false; crate::mididev::MIDI_DEV_MAX];
            for d in 0..inp.nd.min(crate::mididev::MIDI_DEV_MAX) {
                let eng = inp.eng[d];
                if !inp.active[d] || eng == MidiEngine::None {
                    continue;
                }
                let (l, r) = (&mut out.l[d][..n], &mut out.r[d][..n]);
                l.fill(0);
                r.fill(0);
                out.ok[d] = match eng {
                    MidiEngine::Gm => match u.gm.as_deref() {
                        Some(gm) if gm.mode(d) != GmMode::Off => {
                            u.render_timed(d as u8, l, r);
                            true
                        }
                        _ => false,
                    },
                    e => u.render_rom_engine(e, l, r),
                };
            }
            u.lane_end(inp, &mut out.info);
            out.info.ticks = t0.zip(self.clock).map_or(0, |(t, c)| c().wrapping_sub(t));
            self.tx.commit();
            self.rx.pop();
            done += 1;
        }
        if let Some(p) = par {
            p.end();
        }
    }
}

impl Job for PipeSolo<'_> {
    /// 일꾼 코어에서: 입력이 있고 소리 줄에 자리가 있는 동안 그 음원 한 대를 렌더한다 ([`PipeA`] 의 롬 음원 길 그대로)
    fn run(&mut self) {
        // 짝 도우미(음원 안 나누기)가 붙어 있으면 이 일 동안만 함께 — 끝에 놓아 준다
        let par = self.unit.sc55.as_deref().and_then(|s| s.par());
        if let Some(p) = par {
            p.begin();
        }
        let mut done = 0;
        while !self.stop.load(Ordering::Acquire) {
            let (Some(inp), Some(out)) = (self.rx.front(), self.tx.slot()) else { break };
            if chunk_limit(done) {
                break;
            }
            let t0 = self.clock.map(|c| c());
            let u = &mut self.unit;
            u.lane_start(inp);
            let n = inp.n.min(FRAME_MAX);
            out.n = n;
            let (l, r) = (&mut out.l[..n], &mut out.r[..n]);
            l.fill(0);
            r.fill(0);
            out.ok = u.render_rom_engine(self.eng, l, r);
            u.lane_end(inp, &mut out.info);
            out.info.ticks = t0.zip(self.clock).map_or(0, |(t, c)| c().wrapping_sub(t));
            self.tx.commit();
            self.rx.pop();
            done += 1;
        }
        if let Some(p) = par {
            p.end();
        }
    }
}

impl MidiSynth<'_> {
    /// 일꾼 쪽, 조각 시작: 입력 칸의 바이트·설정을 받고 단추 판을 넣는다
    fn lane_start(&mut self, inp: &PipeIn) {
        self.pend = inp.pend;
        self.soft_midi_idle = inp.idle_ok;
        self.want_mirror = inp.mirror;
        if let Some(m) = inp.btn
            && let Some(s) = self.sc55.as_deref_mut()
        {
            s.set_buttons(m);
            self.sc_quiet = 0;
        }
        self.mt_panel(inp.mt_btn);
    }

    /// 일꾼 쪽, 조각 끝: 남은 바이트를 넣고 메인이 읽을 값을 적는다
    fn lane_end(&mut self, inp: &PipeIn, info: &mut LaneInfo) {
        self.pend_flush();
        let (gs, busy) = self.lane_busy(inp);
        self.mirror = self.snap(self.want_mirror);
        info.mirror = self.mirror;
        info.sc_quiet = self.sc_quiet;
        (info.gs_busy, info.busy) = (gs, busy);
        info.rendered = core::mem::take(&mut self.midi_rendered);
        info.idle = core::mem::take(&mut self.midi_idle_frames);
    }

    /// [`MidiSynth::heavy`]·[`MidiSynth::soft_busy`] 를 이 판이 쥔 음원으로: (GS 가 쉬지 않음, 할 일이 있음)
    fn lane_busy(&mut self, inp: &PipeIn) -> (bool, bool) {
        let has = |e: MidiEngine| (0..inp.nd.min(crate::mididev::MIDI_DEV_MAX)).any(|d| inp.active[d] && inp.eng[d] == e);
        let idle_ok = self.soft_midi_idle;
        let quiet = self.sc_quiet >= SC_IDLE_FRAMES;
        let gs = has(MidiEngine::Sc55) && self.sc55.as_deref().is_some_and(|s| s.ready()) && !(idle_ok && quiet);
        let cm_busy = self.cm.as_deref().is_some_and(|c| !c.is_idle());
        let mt = has(MidiEngine::Mt32) && self.mt32.as_deref_mut().is_some_and(|s| s.is_open() && (!idle_ok || s.is_active() || cm_busy));
        let soft = has(MidiEngine::Gm) && self.gm.is_some();
        (gs, gs || mt || soft)
    }
}

impl<'a> MidiSynth<'a> {
    /// 일꾼 없이 이 코어에서 돈 합성 시간을 재어 예산(프레임의 60 %)을 계속 넘으면 롬 음원 소리를 끈다 (MSX·다른 소리가 우선 — CLAUDE.md 1·3번)
    fn shed_watch(&mut self, dt: u64, hz: u64) {
        let budget = hz / 60;
        self.cost = (self.cost * 7 + dt) / 8;
        if self.cost * 100 > budget * 60 {
            self.over += 1;
        } else {
            self.over = 0;
        }
        if self.over >= 90 && !self.shed {
            self.shed = true;
            self.pipe_stat.shed = self.pipe_stat.shed.saturating_add(1);
        }
    }

    /// 일꾼에 맡겨 두었던 음원들을 이 코어로 되돌려 받는다 (일이 끝났거나 거둔 뒤)
    fn take_back(&mut self, pipe: &mut MidiPipe<'a>) {
        let (u, v) = (&mut pipe.a.unit, &mut pipe.solo.unit);
        self.gm = u.gm.take();
        self.mt32 = u.mt32.take().or(v.mt32.take());
        self.cm = u.cm.take().or(v.cm.take());
        // GS 음원과 그 조용한 프레임 수는 작은 판이 GS 를 쥐었으면 그쪽에, 아니면 큰 판에 있다
        self.sc_quiet = if v.sc55.is_some() { v.sc_quiet } else { u.sc_quiet };
        self.sc55 = u.sc55.take().or(v.sc55.take());
        (self.mt_lcd, self.mt_voices, self.mt_meter) = (self.mirror.mt_lcd, self.mirror.mt_voices, self.mirror.mt_meter);
        self.away = false;
    }

    /// 한 프레임의 MIDI 를 맡김 길로 처리한다. 돌려주는 값: `true` = 이 프레임 MIDI 는 `o` 에 담았다(무음 포함) — 옛 길로 또 하지 말 것, `false` = 맡김 길이 아님(옛 길로).
    /// 맡김 자리가 없거나 기계 틀이 없거나 일꾼이 없거나 음원이 가벼우면(쉬는 중 등) 거짓 — 그때는 이 코어에서 예전처럼 합성한다.
    fn pipe_step(&mut self, f: &dyn Fork, n: usize, o: &mut MidiOut) -> bool {
        let Some(pipe) = self.pipe.take() else { return false };
        let r = self.pipe_run(&mut *pipe, f, n, o);
        self.pipe = Some(pipe);
        r
    }

    /// 너무 느림 살피기: 맡김 길 프레임마다 부른다. 2 초 창 안에 쿠션이 여러 번 비었거나 표본을 건너뛰었으면 한 번 알린다 (`too_slow`)
    /// 소리 빔 감시 한 프레임 (진단, 2026-12-16): 크게 나던 MIDI 소리가 [`GAP_MIN`] 프레임 넘게 조용했다가 다시 나면 [`PipeStat::gaps`] 를 올리고
    /// 첫 번째 것의 자세한 값을 [`PipeStat::gap`] 에 둔다. 곡이 끝나 오래 조용하면 버린다. 소리에는 아무 영향 없음
    fn gap_watch(&mut self, peak: i32, piped: bool, idle: bool, shed: bool) {
        let w = &mut self.gw;
        w.frame = w.frame.wrapping_add(1);
        let (bytes, note_on, take) = (w.bytes, w.note_on, w.take);
        (w.bytes, w.note_on, w.take) = (0, 0, 0);
        if let Some(g) = w.cur.as_mut() {
            if peak >= GAP_LOUD {
                g.after = peak;
                let g = *g;
                w.cur = None;
                w.loud = 1;
                (w.peak_sec, w.sec_n) = (peak, 1);
                if g.frames > GAP_MIN {
                    if self.pipe_stat.gaps == 0 {
                        self.pipe_stat.gap = g;
                    }
                    self.pipe_stat.gaps = self.pipe_stat.gaps.saturating_add(1);
                }
                return;
            }
            if peak > GAP_QUIET {
                // 조용하지는 않지만 아직 크지도 않음: 세기만
                g.frames += 1;
            } else {
                g.frames += 1;
                g.zero += u32::from(peak == 0);
            }
            g.piped += u32::from(piped);
            g.took += u32::from(take & 1 != 0);
            g.late += u32::from(take & 2 != 0);
            g.under += u32::from(take & 4 != 0);
            g.silent_chunk += u32::from(take & 8 != 0);
            g.idle += u32::from(idle);
            g.shed += u32::from(shed);
            g.bytes = g.bytes.saturating_add(bytes);
            g.note_on = g.note_on.saturating_add(note_on);
            if g.frames > GAP_GIVE_UP {
                w.cur = None;
                w.loud = 0;
            }
            return;
        }
        if peak >= GAP_LOUD {
            w.loud = w.loud.saturating_add(1);
        } else if peak > GAP_QUIET {
            // 작게 나는 중: 크게 난 셈은 그대로
        } else if w.loud >= 30 {
            w.cur = Some(GapInfo {
                frames: 1,
                zero: u32::from(peak == 0),
                piped: u32::from(piped),
                took: u32::from(take & 1 != 0),
                late: u32::from(take & 2 != 0),
                under: u32::from(take & 4 != 0),
                idle: u32::from(idle),
                shed: u32::from(shed),
                silent_chunk: u32::from(take & 8 != 0),
                bytes,
                note_on,
                before: w.peak_sec,
                after: 0,
                at: w.frame,
            });
            return;
        } else {
            w.loud = 0;
        }
        w.sec_n += 1;
        w.peak_sec = w.peak_sec.max(peak);
        if w.sec_n >= 60 {
            (w.peak_sec, w.sec_n) = (peak, 0);
        }
    }

    fn slow_watch(&mut self, under: bool) {
        if self.fast {
            (self.slow_win, self.slow_under) = (0, 0);
            return;
        }
        self.slow_win += 1;
        self.slow_under += u32::from(under);
        if self.slow_win < SLOW_WIN {
            return;
        }
        if !self.slow_told && (self.slow_under >= SLOW_UNDER || self.pipe_stat.skipped > 0) {
            self.slow_told = true;
            self.pipe_stat.too_slow = 1;
        }
        (self.slow_win, self.slow_under) = (0, 0);
    }

    fn pipe_run(&mut self, whole: &mut MidiPipe<'a>, f: &dyn Fork, n: usize, o: &mut MidiOut) -> bool {
        let want = usize::from(self.cush_want).min(CUSH_MAX);
        let can = self.midibus.is_some() && f.lanes() >= 2 && f.has_slot(PIPE_SLOT);
        if !self.away {
            let (hg, hm) = self.heavy();
            // 가벼운 GM(FM·SoundFont)만 꽂혀 있어도 일꾼이 있으면 맡긴다 — 메인 코어는 되도록 MIDI 계산을 안 한다 (마스터님 2026-12-12)
            if !(hg || hm || self.soft_busy()) || !can {
                return false;
            }
            self.pipe_enter(whole, f, hg);
            self.pipe_feed(whole, n);
            if !self.pipe_kick(whole, f, (true, true)) {
                // 못 맡김(일꾼이 막 사라짐 등): 되돌리고 이 코어에서 예전처럼
                self.reclaim_keep(whole, Some(f));
                return false;
            }
            return true;
        }
        // 두 판이 일꾼에서 끝났나 (안 맡긴 칸의 poll 은 늘 참)
        let split = whole.split.is_some();
        let a_slot = if split { PIPE_SLOT_REST } else { PIPE_SLOT };
        let done_a = f.poll(a_slot);
        let done_b = !split || f.poll(PIPE_SLOT);
        let done = done_a && done_b;
        if !done {
            f.pair_rescue();
        }
        let got = self.pipe_take(whole, n, o, want);
        // 떠나기: 음원이 한가해졌고(줄에 남은 입력은 모두 빈 칸) 보낼 것도 없거나, 더는 맡길 수 없게 됐을 때 — 일이 끝난 때만이라 기다리지 않는다
        let idle = !whole.busy && whole.quiet_in >= OUT_N && self.pend.n == 0 && self.btn.n == 0 && self.mt_btn.n == 0;
        if done && (idle || !can) && whole.in_a.is_empty() && whole.in_b.is_empty() {
            self.reclaim_keep(whole, Some(f));
            return got;
        }
        self.pipe_feed(whole, n);
        if !self.pipe_kick(whole, f, (done_a, done_b)) {
            self.reclaim_keep(whole, Some(f));
            return got;
        }
        true
    }

    /// 음원들을 일꾼 쪽 묶음으로 넘긴다 (줄은 비어 있다)
    fn pipe_enter(&mut self, whole: &mut MidiPipe<'a>, f: &dyn Fork, hg: bool) {
        // 롬 음원 하나와 다른 기계가 함께 꽂혀 있고 일꾼이 둘 이상(코어 셋 이상)이며 칸 2 가 있으면 **늘** 나눈다:
        // 칸 0 = 롬 음원 한 대(작은 판 — GS, GS 가 없으면 MT-32), 칸 2 = 나머지 MT-32·FM·SoundFont(큰 판, 마스터님 결정 2026-12-11 — GM 도 칸 2 로).
        // 2026-12-12 (일꾼 다 쓰기 3단계): GS + FM·SoundFont, MT-32 + FM·SoundFont 도 나눈다 (예전에는 GS + MT-32 일 때만).
        // 한쪽이 한가할 때도 나눠 두면(마스터님 결정 2026-12-11) 곡이 갑자기 무거워져도 이미 두 코어에 퍼져 있어 한 코어에 몰리지 않는다.
        // 코어가 모자라면(CLAUDE.md 3번) 예전처럼 큰 판 하나가 칸 0 에서 모두.
        let solo = if f.lanes() >= 3 && f.has_slot(PIPE_SLOT_REST) { self.solo_dev() } else { None };
        whole.split = solo.map(|(d, _)| d);
        whole.solo_eng = solo.map_or(MidiEngine::None, |(_, e)| e);
        // 첫 조각이 나오기 전까지 전면창이 읽을 사본 (음원이 아직 이 코어에 있을 때)
        self.mirror = self.snap(self.want_mirror);
        let clock = f.clock_fn();
        let (mirror, cm_waves, idle_ok, quiet) = (self.mirror, self.cm_waves, self.soft_midi_idle, self.sc_quiet);
        let u = &mut whole.a.unit;
        u.gm = self.gm.take();
        u.mt32 = self.mt32.take();
        u.cm = self.cm.take();
        u.sc55 = self.sc55.take();
        (u.mirror, u.cm_waves, u.soft_midi_idle, u.sc_quiet) = (mirror, cm_waves, idle_ok, quiet);
        (u.midi_rendered, u.midi_idle_frames, u.shed, u.pend.n) = (0, 0, false, 0);
        whole.a.clock = clock;
        if whole.split.is_some() {
            let v = &mut whole.solo.unit;
            whole.solo.eng = whole.solo_eng;
            if whole.solo_eng == MidiEngine::Sc55 {
                v.sc55 = u.sc55.take();
            } else {
                v.mt32 = u.mt32.take();
                v.cm = u.cm.take();
            }
            (v.mirror, v.cm_waves, v.soft_midi_idle, v.sc_quiet) = (mirror, cm_waves, idle_ok, quiet);
            (v.midi_rendered, v.midi_idle_frames, v.shed, v.pend.n) = (0, 0, false, 0);
        }
        whole.solo.clock = clock;
        whole.gs_par = whole.solo.unit.sc55.as_deref().or(whole.a.unit.sc55.as_deref()).is_some_and(|s| s.par().is_some());
        (whole.busy, whole.gs_busy, whole.quiet_in) = (true, hg, 0);
        self.primed = false;
        self.away = true;
    }

    /// 이번 프레임을 입력 줄에 넣는다. 줄이 가득이면(음원이 못 따라감) 그 프레임 표본은 건너뛰고, 바이트·단추는 그대로 두어 다음 칸에 함께 싣는다
    fn pipe_feed(&mut self, whole: &mut MidiPipe<'a>, n: usize) {
        let split = whole.split.is_some();
        if whole.in_a.free() == 0 || (split && whole.in_b.free() == 0) {
            if n > 0 {
                self.pipe_stat.skipped = self.pipe_stat.skipped.saturating_add(1);
            }
            return;
        }
        let btn = self.btn.pop();
        if btn.is_some() {
            self.sc_quiet = 0; // 단추를 누른 프레임은 한가해서 건너뛰지 않게 (`btn_apply` 와 같음)
        }
        let mt_btn = self.mt_btn.pop();
        whole.quiet_in = if self.pend.n == 0 && btn.is_none() && mt_btn.is_none() { whole.quiet_in.saturating_add(1) } else { 0 };
        let (nd, active) = self.midibus.as_deref().map_or((0, [false; crate::mididev::MIDI_DEV_MAX]), |b| {
            (b.n.min(crate::mididev::MIDI_DEV_MAX), core::array::from_fn(|d| d < b.n && b.dev[d].active))
        });
        // 나눴으면 작은 판의 음원 바이트는 작은 판으로, 나머지는 큰 판으로 (대상마다 차례는 그대로)
        let solo_to = if whole.solo_eng == MidiEngine::Sc55 { PEND_SC55 } else { PEND_MT32 };
        for (is_solo, tx) in [(false, &mut whole.in_a), (true, &mut whole.in_b)] {
            if is_solo && !split {
                continue;
            }
            let Some(s) = tx.slot() else { continue };
            s.n = n.min(FRAME_MAX);
            (s.btn, s.mt_btn) = (btn, mt_btn);
            (s.nd, s.active, s.eng) = (nd, active, self.midi_dev_eng);
            (s.mirror, s.idle_ok) = (self.want_mirror, self.soft_midi_idle);
            s.pend.n = 0;
            for k in 0..self.pend.n {
                if !split || (self.pend.to[k] == solo_to) == is_solo {
                    s.pend.push_from(&self.pend, k);
                }
            }
            tx.commit();
        }
        self.pend.clear();
    }

    /// 입력이 남아 있고 일이 안 도는 판을 일꾼에 맡긴다. `false` = 어느 일꾼에도 못 맡김 (부른 쪽이 거둔다)
    fn pipe_kick(&mut self, whole: &mut MidiPipe<'a>, f: &dyn Fork, (done_a, done_b): (bool, bool)) -> bool {
        let split = whole.split.is_some();
        let a_slot = if split { PIPE_SLOT_REST } else { PIPE_SLOT };
        let need_a = done_a && !whole.in_a.is_empty() && whole.out_a.len() < OUT_N;
        let need_b = split && done_b && !whole.in_b.is_empty() && whole.out_b.len() < OUT_N;
        if !(need_a || need_b) {
            return true;
        }
        // 짝 도우미 (음원 한 대 안을 표본마다 둘로 — SC-8850 XP 두 칩): 판이 쓰는 일꾼(나눴으면 둘, 아니면 하나) 말고도 일꾼이 남을 때만.
        // 도우미는 렌더하는 동안 붙어 기다리며 코어 하나를 잡는다 — 코어가 적으면 안 쓴다 (CLAUDE.md 3번). 렌더 판보다 먼저 맡긴다(판이 시작한 뒤 짝을 열면 못 닫을 수 있음)
        let gs_need = if split && whole.solo_eng == MidiEngine::Sc55 { need_b } else { need_a };
        let used = if split { 2 } else { 1 };
        let paired = gs_need && whole.gs_busy && whole.gs_par && f.lanes() >= used + 2 && f.pair_open();
        let mut running = !done_a || (split && !done_b);
        let mut spawned = false;
        // 나눔: 롬 음원 한 대(가장 무거움)를 칸 0 에 먼저. 한 판이 일꾼에 있는데 다른 판을 못 맡기면(칸이 막 참 등 드문 때) 이 코어에서 지금 해 둔다(소리·차례는 같음)
        if need_b {
            if f.spawn(PIPE_SLOT, &mut whole.solo) {
                (running, spawned) = (true, true);
            } else if running {
                whole.solo.run();
            } else {
                if paired {
                    f.pair_close();
                }
                return false;
            }
        }
        if need_a {
            if f.spawn(a_slot, &mut whole.a) {
                spawned = true;
            } else if running {
                whole.a.run();
            } else {
                if paired {
                    f.pair_close();
                }
                return false;
            }
        }
        if spawned {
            self.pipe_stat.launched = self.pipe_stat.launched.saturating_add(1);
            if paired {
                self.pipe_stat.paired = self.pipe_stat.paired.saturating_add(1);
                self.pipe_stat.helpers = self.pipe_stat.helpers.max(f.pair_helpers().max(1) as u32);
            }
        }
        true
    }

    /// 꺼낼 수 있는 조각 수 (나눴으면 두 소리 줄에 다 있는 것)
    fn pipe_ready(whole: &MidiPipe<'a>) -> usize {
        if whole.split.is_some() { whole.out_a.len().min(whole.out_b.len()) } else { whole.out_a.len() }
    }

    /// 이번 프레임에 틀 조각을 꺼내 `o` 에 섞는다 (일이 아직 돌고 있어도). 꺼냈으면 `true`.
    /// 처음(또는 깊이를 늘린 뒤)에는 쿠션이 바라는 깊이(`want`)만큼 쌓인 뒤에야 튼다 — 그 뒤로는 프레임마다 하나씩.
    fn pipe_take(&mut self, whole: &mut MidiPipe<'a>, n: usize, o: &mut MidiOut, want: usize) -> bool {
        let have = Self::pipe_ready(whole);
        // 일꾼이 밀렸다: 이번 프레임에 틀 것 말고는 앞서 만들어 둔 것이 쿠션만큼 없다 (MSX 는 기다리지 않음)
        let behind = self.primed && have <= want;
        if behind {
            self.pipe_stat.late = self.pipe_stat.late.saturating_add(1);
        }
        let (mut got, mut under) = (false, false);
        if behind {
            self.gw.take |= 2;
        }
        if self.primed || have > want {
            // 지연을 줄일 수 있을 때만 이번 조각의 크기를 본다
            let quiet = Self::pipe_ready(whole) > want + 1 && !Self::chunk_sounds(whole);
            if let Some(any) = self.play_out(whole, n, o) {
                self.primed = true;
                got = true;
                self.gw.take |= if any { 1 } else { 1 | 8 };
                if behind {
                    self.pipe_stat.cushion = self.pipe_stat.cushion.saturating_add(1);
                }
                // 깊이보다 많이 남아 있는데(늦음이 쌓였을 때) 꺼낸 조각과 다음 조각이 둘 다 소리가 없으면 다음 것을 버려 지연을 줄인다
                if quiet && Self::pipe_ready(whole) > want && !Self::chunk_sounds(whole) {
                    self.chunk_out(whole, None);
                }
            } else {
                // 쿠션까지 비었다: 이 프레임 MIDI 는 늦게 나간다 (입력 줄에 남아 있으니 표본을 버리지 않고 이어 감)
                under = true;
                self.gw.take |= 4;
                self.pipe_stat.under = self.pipe_stat.under.saturating_add(1);
            }
        }
        // 한참 밀렸다가 몰아 만들어 너무 많이 쌓였으면 가장 오래된 것부터 버린다 (건너뜀으로 센다)
        while Self::pipe_ready(whole) > OUT_LIMIT {
            self.chunk_out(whole, None);
            self.pipe_stat.skipped = self.pipe_stat.skipped.saturating_add(1);
        }
        self.slow_watch(under);
        got
    }

    /// 맨 앞 조각에 들리는 소리가 있나 (GM 음원은 조용해도 늘 조각을 내므로 크기로 본다)
    fn chunk_sounds(whole: &mut MidiPipe<'a>) -> bool {
        let split = whole.split.is_some();
        let loud = |n: usize, l: &[i32], r: &[i32]| l.iter().take(n).chain(r.iter().take(n)).any(|v| v.unsigned_abs() > 4);
        whole.out_a.front().is_some_and(|c| c.ok.iter().enumerate().any(|(d, &ok)| ok && loud(c.n, &c.l[d][..], &c.r[d][..])))
            || (split && whole.out_b.front().is_some_and(|c| c.ok && loud(c.n, &c.l[..], &c.r[..])))
    }

    /// 이번 프레임 `n` 표본을 조각들로 채운다. 프레임이 조각보다 많이 짧으면(MSX 가 디스크를 기다려 일찍 끝난 프레임) 남은 표본은 다음에 이어 쓰고,
    /// 많이 길면 다음 조각까지 꺼낸다 — 한 표본도 건너뛰지 않는다. 한두 표본 차이는 예전처럼 [`MidiSynth::chunk_out`] 가 맞춘다
    fn play_out(&mut self, whole: &mut MidiPipe<'a>, n: usize, o: &mut MidiOut) -> Option<bool> {
        let n = n.min(FRAME_MAX);
        let (mut at, mut any) = (0, None);
        while at < n {
            let left = whole.out_a.front().map_or(0, |c| c.n.min(FRAME_MAX).saturating_sub(whole.off));
            // 이 조각으로 끝까지 채우나 (모자란 한두 표본은 마지막 값으로)
            let last = left + CHUNK_SLACK >= n - at || Self::pipe_ready(whole) < 2;
            let k = if last { n - at } else { left };
            let Some(a) = self.chunk_out(whole, Some((at, k, o))) else { break };
            any = Some(any.unwrap_or(false) | a);
            at += k.max(1);
        }
        any
    }

    /// 조각 하나를 줄에서 꺼낸다: 전면창 사본·세는 값을 받고, `play` 면 기계 틀의 음량·좌우·끄기를 거쳐 `o` 에 섞는다
    /// ([`MidiSynth::render_frame_inner`] 의 합치기와 같은 계산). 이번 프레임이 조각보다 길면 모자란 꼬리는 마지막 값을 이어 채운다(0 으로 두면 딸깍).
    /// 돌려주는 값: 소리가 있었나, 꺼낼 조각이 없으면 `None`
    fn chunk_out(&mut self, whole: &mut MidiPipe<'a>, play: Option<(usize, usize, &mut MidiOut)>) -> Option<bool> {
        let split = whole.split;
        let a = whole.out_a.front()?;
        let b = if split.is_some() { Some(whole.out_b.front()?) } else { None };
        let any = a.ok.contains(&true) || b.as_ref().is_some_and(|b| b.ok);
        let off = whole.off;
        let (mut keep, mut n_used) = (false, 0);
        if let Some((at, n, o)) = play {
            n_used = n;
            let nd = self.midibus.as_deref().map_or(0, |b| b.n).min(crate::mididev::MIDI_DEV_MAX);
            let mut gp = [(0i32, 0i32); crate::mididev::MIDI_DEV_MAX];
            if let Some(bus) = self.midibus.as_deref_mut() {
                for d in 0..nd {
                    let dv = &mut bus.dev[d];
                    dv.lvl = 0;
                    gp[d] = (if dv.mute { 0 } else { i32::from(dv.vol) }, i32::from(dv.pan));
                }
            }
            let k = a.n.min(FRAME_MAX).saturating_sub(off);
            keep = k > n + CHUNK_SLACK;
            let (mut ml, mut mr) = ([0i32; FRAME_MAX], [0i32; FRAME_MAX]);
            let mut played = false;
            if k > 0 {
                for d in 0..nd {
                    if a.ok[d] {
                        self.mix_dev_to(d, k, gp[d], (&a.l[d][off..off + k], &a.r[d][off..off + k]), (&mut ml, &mut mr));
                        played = true;
                    }
                }
                // 작은 판(롬 음원 한 대)의 몫 — 정수 더하기라 기계 차례와 상관없이 같은 값
                if let Some(dg) = split
                    && let Some(b) = b.as_ref()
                    && b.ok
                    && dg < nd
                {
                    let k = k.min(b.n.saturating_sub(off));
                    self.mix_dev_to(dg, k, gp[dg], (&b.l[off..off + k], &b.r[off..off + k]), (&mut ml, &mut mr));
                    played = true;
                }
            }
            let m = k.min(n);
            if m > 0 && played {
                for i in 0..n {
                    let k = i.min(m - 1);
                    o.ml[at + i] += ml[k];
                    o.mr[at + i] += mr[k];
                }
                o.any = true;
            }
        }
        if keep {
            // 남은 표본은 다음 부름이 이어 쓴다
            whole.off = off + n_used;
            return Some(any);
        }
        whole.off = 0;
        // 사본·세는 값: 나눴으면 GS(또는 MT-32) 몫은 작은 판의 것
        let mut mirror = a.info.mirror;
        let (mut sc_quiet, mut gs_busy, mut busy) = (a.info.sc_quiet, a.info.gs_busy, a.info.busy);
        let (mut ticks, mut rendered, mut idle) = (a.info.ticks, a.info.rendered, a.info.idle);
        if let Some(b) = b {
            let i = &b.info;
            if whole.solo_eng == MidiEngine::Sc55 {
                let v = &i.mirror;
                (mirror.model, mirror.ready, mirror.panel, mirror.voices) = (v.model, v.ready, v.panel, v.voices);
                (mirror.bits, mirror.clcd, mirror.sc55_mk1, mirror.midi_in, mirror.wide) = (v.bits, v.clcd, v.sc55_mk1, v.midi_in, v.wide);
                sc_quiet = i.sc_quiet;
            } else {
                let v = &i.mirror;
                (mirror.cm, mirror.mt_lcd, mirror.mt_voices, mirror.mt_meter) = (v.cm, v.mt_lcd, v.mt_voices, v.mt_meter);
            }
            gs_busy |= i.gs_busy;
            busy |= i.busy;
            ticks = ticks.max(i.ticks);
            rendered += i.rendered;
            idle += i.idle;
            whole.out_b.pop();
        }
        whole.out_a.pop();
        self.mirror = mirror;
        self.sc_quiet = sc_quiet;
        self.midi_rendered += rendered;
        self.midi_idle_frames += idle;
        (whole.gs_busy, whole.busy) = (gs_busy, busy);
        // 시험판 로그(10 초 줄): 조각 하나를 만든 일꾼 시간 — 나눴으면 두 판 가운데 긴 쪽
        if ticks > 0 {
            self.pipe_stat.busy_ticks = self.pipe_stat.busy_ticks.saturating_add(ticks);
            self.pipe_stat.timed = self.pipe_stat.timed.saturating_add(1);
            self.pipe_stat.max_ticks = self.pipe_stat.max_ticks.max(ticks);
        }
        Some(any)
    }

    /// 맡김 길을 거둔다: 일꾼은 지금 조각만 끝내고 나오며(**기다림**), 음원들을 되찾는다. 줄에 남은 바이트·단추는 차례대로 `pend`·대기열 앞에 되돌린다
    /// (만들어 둔 소리는 버림). 넣기는 부른 쪽이
    fn reclaim_keep(&mut self, whole: &mut MidiPipe<'a>, f: Option<&dyn Fork>) {
        let split = whole.split.is_some();
        whole.stop.store(true, Ordering::Release);
        if let Some(f) = f {
            if split {
                f.cancel(PIPE_SLOT_REST);
            }
            f.cancel(PIPE_SLOT);
            f.pair_close();
        }
        whole.stop.store(false, Ordering::Release);
        while self.chunk_out(whole, None).is_some() {}
        while whole.out_a.front().is_some() {
            whole.out_a.pop();
        }
        while whole.out_b.front().is_some() {
            whole.out_b.pop();
        }
        // 단추 판은 그 음원을 쥔 판의 것만 (두 줄에 같은 판이 실려 있음)
        let b_sc = split && whole.solo.unit.sc55.is_some();
        let b_mt = split && whole.solo.unit.mt32.is_some();
        self.take_back(whole);
        let newer = self.pend;
        self.pend.clear();
        let (mut btn, mut nb) = ([0u32; IN_N], 0);
        let (mut mt, mut nm) = ([0u32; IN_N], 0);
        for (is_b, rx) in [(false, &mut whole.a.rx), (true, &mut whole.solo.rx)] {
            while let Some(s) = rx.front() {
                for k in 0..s.pend.n {
                    if !self.pend.push_from(&s.pend, k) {
                        self.pend_flush(); // 가득: 앞의 것부터 넣어 비운다 (버리지 않음)
                        self.pend.push_from(&s.pend, k);
                    }
                }
                if is_b == b_sc
                    && let Some(m) = s.btn
                    && nb < IN_N
                {
                    (btn[nb], nb) = (m, nb + 1);
                }
                if is_b == b_mt
                    && let Some(m) = s.mt_btn
                    && nm < IN_N
                {
                    (mt[nm], nm) = (m, nm + 1);
                }
                rx.pop();
            }
        }
        for k in 0..newer.n {
            if !self.pend.push_from(&newer, k) {
                self.pend_flush();
                self.pend.push_from(&newer, k);
            }
        }
        for &m in btn[..nb].iter().rev() {
            self.btn.push_front(m);
        }
        for &m in mt[..nm].iter().rev() {
            self.mt_btn.push_front(m);
        }
        whole.a.unit.pend.n = 0;
        whole.solo.unit.pend.n = 0;
        whole.split = None;
        whole.solo_eng = MidiEngine::None;
        self.primed = false;
    }

    /// 일꾼에 맡겨 둔 합성이 있으면 거둬 음원들을 되찾는다 ([`Msx::midi_home`]). 남은 바이트는 이 코어에서 바로 넣는다
    fn reclaim(&mut self, f: Option<&dyn Fork>) {
        if !self.away {
            return;
        }
        let Some(pipe) = self.pipe.take() else {
            self.away = false;
            return;
        };
        self.reclaim_keep(&mut *pipe, f);
        self.pipe = Some(pipe);
        (self.slow_win, self.slow_under, self.slow_told) = (0, 0, false);
        // 렌더하지 않은 바이트는 시각 자리 없이 차례대로 바로 넣는다 (이 길은 설정을 바꾸는 드문 때뿐)
        self.pend_flush();
    }

    /// 음원들의 읽기 전용 사본: 모델 이름·CM 유무·SoundFont 방식은 늘, 전면창 값(글자·목소리·점 화면)은 `full` 일 때만 (읽기만 함)
    fn snap(&self, full: bool) -> GsMirror {
        let mut r = GsMirror::none();
        r.cm = self.cm.is_some();
        (r.mt_lcd, r.mt_voices, r.mt_meter) = if full { (self.mt_lcd, self.mt_voices, self.mt_meter) } else { (None, None, None) };
        if let Some(g) = self.gm.as_deref() {
            for i in 0..(crate::mididev::MIDI_DEV_MAX + 1).min(32) {
                if g.mode(i) == crate::gmsynth::GmMode::Sf2 {
                    r.sf2 |= 1 << i;
                }
            }
            if full {
                for (i, x) in r.gm.iter_mut().enumerate() {
                    if g.mode(i) != crate::gmsynth::GmMode::Off {
                        *x = Some((g.voices(i).min(255) as u8, g.chan_levels(i)));
                    }
                }
            }
        }
        if let Some(s) = self.sc55.as_deref() {
            r.model = s.model_name();
            r.sc55_mk1 = s.mk1();
            r.ready = s.ready();
            r.midi_in = (s.midi_dropped(), s.midi_backlog());
            if full {
                let mut buf = [0u8; crate::gs::GFX_BYTES];
                r.bits = s.lcd_bits(&mut buf).map(|d| (buf, d));
                r.panel = s.panel();
                r.clcd = s.char_lcd();
                r.voices = s.voices();
                // 넓은 점 화면: 바뀐 때만 그림을 다시 뽑는다 (아니면 지난 사본의 그림)
                if let Some(g) = s.lcd_wide_gen() {
                    r.wide = match self.mirror.wide {
                        Some((pg, img)) if pg == g => Some((g, img)),
                        _ => {
                            let mut img = [0u8; crate::gs::WIDE_BYTES];
                            s.lcd_wide(&mut img).then_some((g, img))
                        }
                    };
                }
            }
        }
        r
    }

    /// 음원들의 사본: 음원이 이 코어에 있으면 지금 값을, 일꾼에 가 있으면 끝난 판(없으면 맡길 때)의 사본 — 기다리지 않는다 ([`Msx::midi_mirror`] 를 켜 두면 전면창 값까지)
    pub fn gs_view(&self) -> GsMirror {
        if self.away { self.mirror } else { self.snap(self.want_mirror) }
    }
}

/// MSX 보호용 맡김 자리([`MidiPipe`])를 꽂거나 뺀다(`None` = 예전처럼 한 프레임 안에서 합성하고 끝날 때까지 기다림). 껍데기가 한 번 잡아 빌려 준다.
pub fn enable_midipipe<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, p: Option<&'a mut MidiPipe<'a>>) {
    m.dev.midi_home();
    m.dev.ext.synth.pipe = p;
}

impl<O: IoObserver> Msx<'_, O> {
    /// 맡김 세는 값을 돌려주고 지운다 (10 초 로그). GS 롬 음원 MIDI IN 줄이 버린 메시지(지난번 뒤 늘어난 것)와 지금 쌓인 바이트도 함께 —
    /// 음원이 일꾼에 가 있으면 맡길 때 받아 둔 사본에서 읽는다 (기다리지 않음)
    pub fn midi_pipe_stat_take(&mut self) -> PipeStat {
        let sy = &mut self.ext.synth;
        let (dropped, backlog) = if sy.away { sy.mirror.midi_in } else { sy.sc55.as_deref().map_or((0, 0), |s| (s.midi_dropped(), s.midi_backlog())) };
        // 음원을 바꿔 세는 값이 줄었으면 처음부터
        let seen = if dropped < sy.in_drop_seen { 0 } else { sy.in_drop_seen };
        sy.in_drop_seen = dropped;
        let mut st = core::mem::take(&mut sy.pipe_stat);
        st.synth_dropped = dropped - seen;
        st.backlog = backlog;
        st
    }

    /// 맡김 길 쿠션 깊이 (프레임, [`CUSH_MAX`] 까지): MSX 가 보내는 MIDI 는 [`CUSH_MSX`], 전면창 파일 연주 동안은 [`CUSH_FILE`].
    /// 늘리면 그만큼 쌓일 때까지 튼 소리가 늦고, 줄이면 조용할 때 남는 것을 버려 맞춘다
    pub fn midi_cushion(&mut self, frames: u8) {
        let sy = &mut self.ext.synth;
        let k = frames.min(CUSH_MAX as u8);
        if k > sy.cush_want {
            sy.primed = false; // 늘림: 새 깊이까지 다시 쌓는다 (그동안 몇 프레임 늦게 나감)
        }
        sy.cush_want = k;
    }

    /// 음원이 일꾼에 가 있나 (진단·시험)
    pub fn midi_away(&self) -> bool {
        self.ext.synth.away
    }

    /// 전면창용 GS 음원 값 ([`MidiSynth::gs_view`]) — 일꾼에 가 있어도 읽을 수 있다
    pub fn gs_view(&self) -> GsMirror {
        self.ext.synth.gs_view()
    }
}

/// 믹서 채널 — 9.0.23 `msx_ch_info` 중 R 에 있는 음원만(차례도 그 표대로, 키 클릭은 끝). 설정 파일 키 = [`Ch::key`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ch {
    Psg,
    Scc,
    Mm,
    Pcm,
    Ma,
    /// 둘째 MSX-AUDIO (자리 1, 슬레이브 C2h·C3h — 2026-11-28 카트리지 하나 = 채널 하나, 9.0.23 에 없음)
    Ma2,
    Ms,
    /// Makoto — YM2608 칩 하나라 FM·ADPCM·리듬·SSG 가 이 한 채널 (9.0.23 은 SSG 를 MAKSSG 로 따로 뺐음, 2026-11-28 합침)
    Mk,
    Sfg,
    /// Yamanooto 카트리지 — SCC-I 와 보조 PSG(포트 10h~12h)가 한 카트리지라 이 한 채널 (2026-11-28, 9.0.23 은 SCC·PSG2 로 나눴음)
    Yamanooto,
    /// MFR SCC+ 카트리지 — SCC-I 와 내장 PSG(포트 10h~12h)가 이 한 채널 (2026-11-28, 9.0.23 은 SCC·PSG2 로 나눴음)
    Mfr,
    Joyrex,
    Dual,
    /// X86 Multimedia 소리 (MP3, 9.0.23 `MSX_CH_MMX` — turbo R PCM 과 따로)
    Mmx,
    /// FM Towns 음원 (YM2612 + RF5C68, 9.0.23 `MSX_CH_FMT`)
    Fmt,
    /// HRA! Y8960 카트리지 — 안의 음원 모두(카트리지의 믹서가 좌우·음량을 정함)
    Y8960,
    /// 소프트웨어 MIDI 음원(GM FM 방식, 9.0.23 `MSX_CH_MIDI`)
    Midi,
    Key,
    /// I-O 동작음 (드라이브·하드·카세트·프린터·카트리지, 9.0.23 `MSX_CH_IO`) — 처음 음량 0
    Io,
}

/// 섞은 소리 한 프레임을 16비트로 자르기 전 값 그대로 (`Sound::wide_l`·`wide_r`). 출력단이 직류를 먼저 뺀 뒤 자르려고 쓴다.
/// 같은 프레임의 `out_l`·`out_r` 을 자르기 전 값이라 기계 상태 비교(`Debug`)에는 안 나타난다.
#[derive(Clone, Copy)]
pub struct Wide(pub [i32; FRAME_MAX]);

impl core::fmt::Debug for Wide {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Wide")
    }
}

/// 한 프레임의 채널 입력판 두 장 — MSX 음원들(`msx`)과 MIDI 기기들(`midi`). 믹서(`mixer::mix_down`)가 이 둘을 받아 섞는다
#[derive(Debug)]
pub struct Boards {
    pub msx: crate::mixer::ChanIn<{ Ch::N }>,
    pub midi: crate::mixer::ChanIn<{ Ch::N }>,
}

/// 채널별 최대 진폭 한 벌 ([`Msx::lvl`]). 매 프레임 다시 재는 값이라 기계 상태 비교(`Debug`)에는 안 나타난다.
#[derive(Clone, Copy)]
pub struct Meters(pub [u16; Ch::N]);

impl core::fmt::Debug for Meters {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("Meters")
    }
}

impl Ch {
    pub const N: usize = 19;
    pub const ALL: [Ch; Ch::N] = [Ch::Psg, Ch::Scc, Ch::Mm, Ch::Pcm, Ch::Ma, Ch::Ma2, Ch::Ms, Ch::Mk, Ch::Sfg, Ch::Yamanooto, Ch::Mfr, Ch::Joyrex, Ch::Dual, Ch::Mmx, Ch::Fmt, Ch::Y8960, Ch::Midi, Ch::Key, Ch::Io];

    /// 믹서에서 좌우 팬을 쓸 수 있는 채널인가 (9.0.23 `msx_ch_info[].pan_ok` — 키 클릭 KBD 만 안 됨)
    pub const fn pan_ok(self) -> bool {
        !matches!(self, Ch::Key)
    }

    /// 설정 파일 키 (9.0.23 `msx_ch_info[].key` — `Mix<키>`·`Mute<키>`)
    pub const fn key(self) -> &'static str {
        match self {
            Ch::Psg => "PSG",
            Ch::Scc => "SCC",
            Ch::Mm => "M-M",
            Ch::Pcm => "PCM",
            Ch::Ma => "M-A",
            Ch::Ma2 => "M-A2",
            Ch::Ms => "M-S",
            Ch::Mk => "MAKOTO",
            Ch::Sfg => "OPP",
            Ch::Yamanooto => "YAMANOOTO", // 9.0.23 의 PSG2·MAKSSG 키는 읽지도 쓰지도 않음 (카트리지 하나 = 채널 하나)
            Ch::Mfr => "MFRSCC",
            Ch::Joyrex => "JOYREX",
            Ch::Dual => "DUALPSG",
            Ch::Mmx => "MMX",
            Ch::Fmt => "FMTOWNS",
            Ch::Y8960 => "Y8960",
            Ch::Midi => "MIDI",
            Ch::Key => "KBD",
            // 옛 판의 `MixI-O` 줄이 남아 있어도 처음이 무음이게 새 이름 (2026-12-29)
            Ch::Io => "IoSnd",
        }
    }

    /// 긴 이름 (9.0.23 `msx_ch_info[]` 설명 줄)
    pub const fn name(self) -> &'static str {
        match self {
            Ch::Psg => "PSG (AY-3-8910)",
            Ch::Scc => "SCC (Konami)",
            Ch::Mm => "MSX-MUSIC (YM2413)",
            Ch::Pcm => "PCM (Turbo R)",
            Ch::Ma => "MSX-AUDIO (Y8950)",
            Ch::Ma2 => "MSX-AUDIO 2 (Y8950, C2h)",
            Ch::Ms => "MoonSound (YMF278B)",
            Ch::Mk => "Makoto (YM2608 FM/ADPCM/SSG)",
            Ch::Sfg => "SFG (YM2151/YM2164)",
            Ch::Yamanooto => "Yamanooto (SCC-I + PSG)",
            Ch::Mfr => "MegaFlashROM SCC+ (SCC-I + PSG)",
            Ch::Joyrex => "Joyrex PSG (SN76489)",
            Ch::Dual => "Dual MSX PSG (AY-3-8910/YM2149)",
            Ch::Mmx => "X86 Multimedia (MP3/MP4 sound)",
            Ch::Fmt => "FM Towns (YM2612 + RF5C68)",
            Ch::Y8960 => "Y8960 (SSG/OPLL/OPL2/OPM/SCC)",
            Ch::Midi => "MIDI (software GM synth)",
            Ch::Key => "KBD (Key Click)",
            Ch::Io => "I-O",
        }
    }
}

/// 지금 소리를 내는 소프트웨어 MIDI 음원 (`Msx::midi_engine`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MidiEngine {
    /// 없음·끔
    None,
    /// FM 또는 SoundFont (`gmsynth` GT 인스턴스)
    Gm,
    Mt32,
    Sc55,
}

/// SC-55 가 이만큼(프레임) 이어서 조용하고 MIDI 도 없으면 렌더를 건너뜀 (약 1 초)
const SC_IDLE_FRAMES: u32 = 60;
/// 조용한 프레임의 최대 절댓값 (±32767 기준)
const SC_QUIET_PEAK: i32 = 4;
/// `enable_sc55` 가 롬 부팅을 미리 돌리는 512 표본 덩어리 수 (약 3.2 초 분량)
const SC_BOOT_BLOCKS: usize = 300;
/// `enable_sc55` 가 GS 리셋을 처리시키려고 미리 돌리는 512 표본 덩어리 수 (약 1.4 초 분량)
const SC_WARM_BLOCKS: usize = 130;

impl<'a, O: IoObserver> Msx<'a, O> {
    /// X86 Multimedia 카트리지가 꽂혀 있고 소리 장치가 있는가 (9.0.23 `mvsnd_cart(m) >= 0`)
    pub fn mmedia_on(&self) -> bool {
        self.ext.mm.mvs.is_some() && self.cart_of(Mapper::Mmedia).is_some()
    }

    /// 영상 쪽 포트 틀(24h~27h)이 열려 있는가: Multimedia 카트리지 + USB 상태 상자가 있을 때
    fn mmvid_on(&self) -> bool {
        self.ext.mm.mmu.is_some() && self.ext.mm.mmv.is_some() && self.cart_of(Mapper::Mmedia).is_some()
    }

    /// 실제 USB 를 끼운다(`None` = 뗌 = USB 명령은 오류). 상태 저장·불러오기에는 안 들어간다.
    pub fn set_usb_host(&mut self, host: Option<&'a mut dyn UsbHost>) {
        self.ext.mm.usb_host = host;
        self.sync_usb_cap();
    }

    /// 소리 장치에 "USB MP3 직접 재생이 된다"를 알림 (IDENT 5번째 바이트 bit2): USB 가 있고 USB 접근 상자가 있을 때
    fn sync_usb_cap(&mut self) {
        let on = self.ext.mm.usb_host.is_some() && self.ext.mm.mmu.is_some();
        if let Some(d) = self.ext.mm.mvs.as_deref_mut() {
            // 파일 직접 재생(WAV·FLAC)·USB MP3·긴 이름 조회 모두 USB 호스트(`UsbFile`)가 해 줌
            d.set_caps(on, on, on);
        }
    }

    /// 이 기계에 그 음원이 있는가 (9.0.23 `msx_ch_present` — 믹서에 보일 채널). 진짜 칩·카트리지가 있을 때만 보인다
    /// (본체 VGM 재생기는 2026-11-28 마스터님 결정으로 뺐으므로 9.0.23 의 "VGM 곡이 쓰는 묶음" 조건은 없음)
    pub fn ch_present(&self, c: Ch) -> bool {
        match c {
            Ch::Psg | Ch::Key | Ch::Io => true,
            Ch::Scc => self.slots.carts.iter().flatten().any(|c| c.mapper.has_scc() && !matches!(c.mapper, Mapper::Yamanooto | Mapper::MfrSccP)),
            Ch::Yamanooto => self.cart_of(Mapper::Yamanooto).is_some(),
            Ch::Mfr => self.cart_of(Mapper::MfrSccP).is_some(),
            Ch::Mm => self.opll_on(),
            Ch::Pcm => self.io.tr.pcm || self.cart_of(Mapper::FrScc).is_some(),
            Ch::Ma => self.ext.msx_audio[0].on(),
            Ch::Ma2 => self.ext.msx_audio[1].on(),
            Ch::Ms => self.ms_on(),
            Ch::Mk => self.makoto_on(),
            Ch::Sfg => self.sfg_on(),
            Ch::Joyrex => self.joyrex_on(),
            Ch::Dual => self.dual_on(),
            Ch::Mmx => self.mmedia_on(),
            Ch::Fmt => self.ext.fmd.is_some(),
            Ch::Y8960 => self.y8960_on(),
            Ch::Midi => self.ext.synth.gm.is_some() || self.ext.synth.mt32.is_some() || self.ext.synth.sc55.is_some() || self.ext.synth.away,
        }
    }

    /// 채널 좌우 팬 (−100 ~ 100, 9.0.23 `pan[]` — 믹서가 팬을 못 쓰는 채널(키 클릭 KBD)은 늘 0)
    pub fn set_ch_pan(&mut self, c: Ch, p: i8) {
        self.sound.pan[c as usize] = if c.pan_ok() { p.clamp(-100, 100) } else { 0 };
    }

    /// 채널 음량 % (9.0.23 `ch_vol[]` — 프런트엔드 믹서가 끔이면 0 을 넣는다)
    pub fn set_ch_vol(&mut self, c: Ch, v: u8) {
        let v = v.min(100);
        *match c {
            Ch::Psg => &mut self.sound.vol_psg,
            Ch::Scc => &mut self.sound.vol_scc,
            Ch::Mm => &mut self.sound.vol_mm,
            Ch::Pcm => &mut self.sound.vol_pcm,
            Ch::Ma => &mut self.sound.vol_ma,
            Ch::Ma2 => &mut self.sound.vol_ma2,
            Ch::Ms => &mut self.sound.vol_ms,
            Ch::Mk => &mut self.sound.vol_mk,
            Ch::Sfg => &mut self.sound.vol_sfg,
            Ch::Yamanooto => &mut self.sound.vol_yam,
            Ch::Mfr => &mut self.sound.vol_mfr,
            Ch::Joyrex => &mut self.sound.vol_joyrex,
            Ch::Dual => &mut self.sound.vol_dual,
            Ch::Mmx => &mut self.sound.vol_mmx,
            Ch::Fmt => &mut self.sound.vol_fmt,
            Ch::Y8960 => &mut self.sound.vol_y8960,
            Ch::Midi => &mut self.sound.vol_midi,
            Ch::Key => &mut self.sound.vol_key,
            Ch::Io => &mut self.sound.vol_io,
        } = v;
    }

    fn new(obs: O, kind: VdpKind, vdp_mem: &'a mut [u8]) -> Self {
        Self {
            video: Video {
                vdp: Vdp::new(kind, vdp_mem),
                vdp_base: kind,
                v9: None,
                v9w: None,
                cartw: None,
                v9_vt: 0,
                v9_vl: 0,
                vdp_busy_until: Cycles::ZERO,
                vdp_io_last: Cycles::ZERO,
                line_start: Cycles::ZERO,
                cur_line: 0,
            },
            sound: Sound {
                gate: SndGate::new(),
                psg: Psg::new(),
                pcm: Pcm { da: 0x80, last: 0, n: 0, t: [0; PCM_MAX], v: [0; PCM_MAX] },
                pcm_lines: msx_audio::lines::Lines::new(),
                line_cfg: linemix::LineCfg::new(),
                line_watched: None,
                dac: msx_audio::dacband::DacBand::new(0x80),
                fm_sinc: false,
                sinc: msx_audio::sincres::SincTab::empty(),
                pan: [0; Ch::N],
                lvl: Meters([0; Ch::N]),
                vol_psg: 100,
                vol_key: 100,
                vol_io: 0,
                io: crate::iosnd::IoSnd::default(),
                io_hold: false,
                io_resets: crate::iosnd::Tally(0),
                vol_scc: 100,
                vol_mm: 100,
                vol_ma: 100,
                vol_ma2: 100,
                vol_ms: 100,
                vol_mk: 100,
                vol_sfg: 100,
                vol_pcm: 100,
                vol_yam: 100,
                vol_mfr: 100,
                vol_joyrex: 100,
                vol_midi: 100,
                vol_dual: 100,
                vol_fmt: 100,
                vol_y8960: 100,
                vol_mmx: 100,
                audio: [0; FRAME_MAX],
                out_l: [0; FRAME_MAX],
                out_r: [0; FRAME_MAX],
                wide_l: Wide([0; FRAME_MAX]),
                wide_r: Wide([0; FRAME_MAX]),
                audio_n: 0,
                boards: Boards { msx: crate::mixer::ChanIn::new(&[0; Ch::N], 0), midi: crate::mixer::ChanIn::new(&[0; Ch::N], 0) },
                ext_mix: false,
            },
            io: Io {
                ppi_c: 0,
                kbd: [0xFF; 11],
                row_reads: [0; 11],
                joy: [0; 2],
                mouse_port: -1,
                mouse_btn: 0,
                mouse_phase: 0,
                mouse_pin: 0,
                mouse_cx: 0,
                mouse_cy: 0,
                mouse_lx: 0,
                mouse_ly: 0,
                mouse_t: Cycles::ZERO,
                rtc: Rtc::default(),
                s1985: false,
                sw_id: 0,
                s1985_addr: 0,
                s1985_ram: [0; 16],
                f4: 0,
                f4_status: 0,
                av: false,
                av_reg: [0; 3],
                tr: TurboR::default(),
                printer: Printer::new(),
                tape: crate::tape::Tape::default(),
                kanji: (0, 0),
                kanji_hi_mask: 0x3F,
                kanji_a: [0; 2],
                midi: Midi::new(),
            },
            sys: Sys {
                mapper: MapperRam::default(),
                ram_first: FIRST_FREE_BLOCK,
                free_block: 0,
                fw: Fw::default(),
                fw_switch: false,
                mat_on: false,
                mat_switch: false,
                mat_turbo: false,
                mat_dirty: false,
                mat_pattern: 0,
                mat_c1: 0,
                mat_c2: 0,
                mat_addr: 0,
                mat_sram: [0xFF; 2048], // 처음 SRAM 은 FF
                dos2: (0, 0),
                dos2_bank: 0,
            },
            media: Media {
                fdc: Fdc::default(),
                fdc765: Fdc765::new(),
                fdc_kind: 0,
                fdc_ps: 0,
                fdc_ss: 0,
                fdc_subslotted: false,
                fdc_builtin: false,
                fdc_home: None,
                ide_compat: false,
                chput_n: 0,
                chput_sp: [0; 4],
                chput_ix: [0; 4],
                chput_iy: [0; 4],
                beer_ppi: [0; 4],
                ide_word: 0,
                gide_alt: 0,
                ide: Ide::new(),
                ide_io: [None, None],
                vhd: Vhd::default(),
                vhd_host: None,
                vhd_vols: None,
                vhd_ide: [None, None],
                img_vol: ImgVol::default(),
                img_io: None,
                vhd_pending: 0,
                spc: Mb89352::new(),
                scsi: Wd33c93::new(),
            },
            slots: Slots { cart_at: [None; CART_SLOTS], carts: [const { None }; CARTS_ALL] },
            ext: Ext {
                fmd: None,
                vgs: None,
                geo3d: None,
                joyrex: Joyrex::new(),
                dual: DualPsg::new(),
                msx_audio: [MsxAudio::new(), MsxAudio::new()],
                moon: Moon::new(),
                y8960: None,
                makoto: Makoto::new(),
                music: MsxMusic {
                    opll_dev: false,
                    force: 0,
                    opll: Opll::new(3_579_545, 3_579_545 / 72),
                    alt: crate::engine::MusicAlt::new(),
                    opll_acc: 0,
                    opll_prev: 0,
                    opll_last: 0,
                    opll_quiet: 0,
                    hist: [0; 16],
                },
                mm: Mmedia::new(),
                synth: MidiSynth {
                    gm: None,
                    mt32: None,
                    sc55: None,
                    cm: None,
                    cm_waves: None,
                    midi_synth: crate::gmsynth::GmMode::Fm,
                    jack_off: 0,
                    midibus: None,
                    midi_dev_eng: [MidiEngine::None; crate::mididev::MIDI_DEV_MAX],
                    soft_midi_idle: true,
                    midi_rendered: 0,
                    midi_idle_frames: 0,
                    sc_quiet: 0,
                    midi_wait: false,
                    fx: MidiFx::DEFAULT,
                    pend: MidiPend::new(),
                    btn: BtnQ::new(),
                    mt_btn: BtnQ::new(),
                    mt_lcd: None,
                    mt_voices: None,
                    mt_meter: None,
                    pipe: None,
                    away: false,
                    lines: linemix::LineMidi::new(),
                    mirror: GsMirror::none(),
                    want_mirror: false,
                    gw: GapWatch::EMPTY,
                    pipe_stat: PipeStat { launched: 0, late: 0, dropped: 0, max_ticks: 0, busy_ticks: 0, timed: 0, helpers: 0, shed: 0, cushion: 0, paired: 0, inline: 0, synth_dropped: 0, backlog: 0, under: 0, skipped: 0, too_slow: 0, gaps: 0, gap: GapInfo::EMPTY },
                    uart_fed: 0,
            shed: false,
            cost: 0,
            over: 0,
            cush_want: CUSH_MSX,
            slow_win: 0,
            slow_under: 0,
            slow_told: false,
            fast: false,
            primed: false,
            in_drop_seen: 0,
            dev_lvl: [crate::level::LEVEL_ONE; crate::mididev::MIDI_DEV_MAX],
            solo_lvl: crate::level::LEVEL_ONE,
                },
                net: Network::new(),
                fork: ForkRef(None),
            },
            power_ons: 0,
            frame_start: Cycles::ZERO,
            obs,
        }
    }

    /// 9.0.23 `reset_common` 중 이 기계에 있는 장치 부분 (VDP·PPI·키보드·PSG·카트리지·매퍼 레지스터). CPU·슬롯까지는 [`reset`]. `now` = CPU 시각.
    pub fn reset(&mut self, now: Cycles) {
        self.reset_ex(now, true);
    }

    /// [`Dev::reset`] 의 바탕. `hard` = false 면 소프트 리셋(9.0.23 `msx_soft_reset` = `reset_common` 만): 하드 리셋에서만 하는
    /// MIDI·네트워크 카드·X86 Multimedia 재생기·가상 하드 부팅 표 정리는 건너뜀.
    pub fn reset_ex(&mut self, now: Cycles, hard: bool) {
        self.sound.io_resets.add(); // 동작음: 단추 찰칵
        if hard {
            self.media.vhd.boot_reset();
        } else {
            self.media.vhd.soft_reset(); // 9.0.23 `vhd_lay_soft_reset`: 그 뒤 Del 만 새로 셈
        } // 가상 디스크: 새 부팅 — 드라이브 문자 표(와 Del)를 다시 정함
        self.media.vhd_pending = 0;
        self.sys.mapper.reg = [3, 2, 1, 0];
        self.video.vdp.reset();
        if let Some(v) = self.video.v9.as_mut() {
            v.reset();
        }
        if let Some(g) = self.ext.geo3d.as_deref_mut() {
            g.reset(); // 슬롯 리셋이 Geo3D 엔진도 리셋 (9.0.23 8.7.0)
        }
        self.io.ppi_c = 0;
        self.lines_reset();
        self.io.f4_status = if self.io.f4 == 2 { 0xFF } else { 0x00 };
        self.io.av_reg = [0; 3];
        // 9.0.23 fw_reset: mat_turbo·SRAM·mat_switch 는 그대로
        self.sys.mat_addr = 0;
        self.sys.mat_pattern = 0;
        self.sys.mat_c1 = 0;
        self.sys.mat_c2 = 0;
        self.io.kbd = [0xFF; 11];
        self.sound.psg.reset(now);
        self.ext.dual.psg.reset(now); // Dual MSX PSG 카트리지의 칩 (Yamanooto·MFR SCC+ 의 PSG 는 아래 카트리지마다)
        self.ext.joyrex.sn.reset(now);
        self.sound.pcm.da = 0x80;
        self.sound.pcm.n = 0;
        self.sound.dac.reset(0x80);
        self.media.fdc765.reset();
        self.media.ide.reset();
        self.media.spc.reset(true); // 9.0.23 reset_common: spc_reset(&m->spc, 1)
        self.media.scsi.reset(); // 9.0.23 reset_common: wd_reset(&m->scsi)
        if self.ms_on() {
            self.ext.moon.opl4.reset();
            self.ext.moon.ms_pos = 0;
        }
        for a in self.ext.msx_audio.iter_mut().filter(|a| a.on()) {
            if let Some(o) = a.opl.as_deref_mut() {
                o.reset();
            }
            a.opl_pos = 0;
        }
        if self.makoto_on() {
            self.ext.makoto.reset(); // 9.0.23 msx_reset: ym2608_reset + mk_time_reset
        }
        if let Some(y) = self.ext.y8960.as_mut() {
            y.reset(now); // I/O 는 다시 꺼짐. SRAM·ADPCM 메모리는 그대로
        }
        if let Some(d) = self.ext.fmd.as_deref_mut() {
            d.reset(); // 9.0.23 msx_reset: 리셋하면 FM Towns 칩도 처음 상태로
        }
        if let Some(g) = self.ext.vgs.as_deref_mut() {
            g.reset(); // (9.0.23 은 `memset(fmd)` 에 곡 버퍼 상태가 들어 있음)
        }
        if hard && self.cart_of(Mapper::Mmedia).is_some() {
            self.mmedia_reset();
        } else if let Some(v) = self.ext.mm.mmv.as_deref_mut() {
            v.cart_hide(); // 소프트 리셋: 영상 재생은 두되 카트리지 자체 화면이 MSX 를 가리지 않게
        }
        if hard {
            self.io.midi.reset(); // 9.0.23 msx_reset: midi_reset
            self.midi_silence(); // 울리던 음이 리셋 뒤에 남지 않게 (2026-12-13 점검 11번)
        }
        for s in self.sfgs() {
            s.sfg_midi.reset(); // 카트 리셋(table.inc): SFG 카트리지마다 MIDI UART 리셋
        }
        for a in &mut self.ext.msx_audio {
            a.mm_midi.reset(); // 카트 리셋(table.inc): Music Module 마다 MIDI UART 리셋
        }
        self.io.printer.reset(); // 9.0.23 msx_reset 은 프린터 칸을 건드리지 않음 (자리만)
        self.ext.music.opll.reset(); // 9.0.23 opll_update_on: 리셋마다 지움
        self.ext.music.alt.reset();
        self.ext.music.opll_quiet = 0;
        self.media.fdc.reset(); // 드라이브·이미지는 그대로
        if hard {
            self.ext.net.card.reset(); // 9.0.23 msx_reset: netcard_reset (enabled 는 그대로)
        }
        for c in self.slots.carts.iter_mut().flatten() {
            c.reset();
            if c.mapper.has_psg() {
                c.psg.reset(now); // 카트리지 안 PSG (9.0.23 은 본체 `psg2` 하나를 `psg_reset`)
            }
        }
    }

    /// Matsushita 교환 I/O 가 골라졌는가: 장치가 있고 포트 40h 로 ID 8 을 골랐다 (9.0.23 `ior_mat`/`iow_mat` 의 `sw_id == 8`)
    fn mat_sel(&self) -> bool {
        self.sys.mat_on && self.io.sw_id == 8
    }

    /// 9.0.23 `mat_io_read`: 40h = ~8, 41h = 앞면 스위치(비트 7)·터보(비트 0), 43h = 무늬 4비트 둘(읽을 때마다 무늬 2비트 회전),
    /// 49h = SRAM(2 KiB, 주소 자동 +1, 범위 밖 FFh), 그 밖 FFh
    fn mat_read(&mut self, p: u8) -> u8 {
        match p & 0x0F {
            0 => !8,
            1 => {
                let r = if self.sys.mat_switch { 0x7F } else { 0xFF };
                if self.sys.mat_turbo {
                    r & !1
                } else {
                    r
                }
            }
            3 => {
                let hi = if self.sys.mat_pattern & 0x80 != 0 { self.sys.mat_c2 } else { self.sys.mat_c1 };
                let lo = if self.sys.mat_pattern & 0x40 != 0 { self.sys.mat_c2 } else { self.sys.mat_c1 };
                self.sys.mat_pattern = self.sys.mat_pattern.rotate_left(2);
                (hi << 4) | lo
            }
            9 => {
                let r = self.sys.mat_sram.get(usize::from(self.sys.mat_addr)).copied().unwrap_or(0xFF);
                self.sys.mat_addr = (self.sys.mat_addr + 1) & 0x1FFF;
                r
            }
            _ => 0xFF,
        }
    }

    /// 9.0.23 `mat_io_write`: 41h 비트 0 = 0 이면 터보, 43h = 무늬 색 둘, 44h = 무늬, 47h·48h = SRAM 주소(13비트), 49h = SRAM 쓰기(+1)
    fn mat_write(&mut self, p: u8, v: u8) {
        match p & 0x0F {
            1 => self.sys.mat_turbo = v & 1 == 0,
            3 => {
                self.sys.mat_c2 = (v >> 4) & 15;
                self.sys.mat_c1 = v & 15;
            }
            4 => self.sys.mat_pattern = v,
            7 => self.sys.mat_addr = (self.sys.mat_addr & 0xFF00) | u16::from(v),
            8 => self.sys.mat_addr = (self.sys.mat_addr & 0x00FF) | (u16::from(v & 0x1F) << 8),
            9 => {
                if let Some(b) = self.sys.mat_sram.get_mut(usize::from(self.sys.mat_addr)) {
                    *b = v;
                    self.sys.mat_dirty = true;
                }
                self.sys.mat_addr = (self.sys.mat_addr + 1) & 0x1FFF;
            }
            _ => {}
        }
    }

    /// 펌웨어 SRAM (Panasonic 16·32 KB, National 4 KB, Halnote 16 KB — 이 장치가 없으면 빈 조각). 저장은 셸 몫 (9.0.23 persist.c `fw.sram`·`fw.sram_dirty`).
    /// SRAM 은 기계 메모리 영역 안에 있으므로 `mem` 이 필요하다 (`m.dev.fw_sram(&m.mem)`).
    pub fn fw_sram<'m>(&self, mem: &'m MemoryMap<'_>) -> &'m [u8] {
        self.sys.fw.sram(mem)
    }

    /// 펌웨어 SRAM 을 고친다 (저장 파일 불러오기용 — `sram_dirty` 는 안 올림)
    pub fn fw_sram_mut<'m>(&self, mem: &'m mut MemoryMap<'_>) -> &'m mut [u8] {
        self.sys.fw.sram_mut(mem)
    }

    /// 펌웨어 SRAM 이 바뀌었는가 (저장 대기)
    pub fn fw_sram_dirty(&self) -> bool {
        self.sys.fw.sram_dirty
    }

    pub fn clear_fw_sram_dirty(&mut self) {
        self.sys.fw.sram_dirty = false;
    }

    /// Matsushita SRAM 2 KiB (저장은 셸 몫 — 9.0.23 persist.c 는 `fw.mat_sram`·`fw.mat_dirty`)
    pub fn mat_sram(&self) -> &[u8; 2048] {
        &self.sys.mat_sram
    }

    pub fn mat_sram_mut(&mut self) -> &mut [u8; 2048] {
        &mut self.sys.mat_sram
    }

    pub fn mat_dirty(&self) -> bool {
        self.sys.mat_dirty
    }

    pub fn clear_mat_dirty(&mut self) {
        self.sys.mat_dirty = false;
    }

    /// RS-232C 카트리지 상태 (꽂혀 있지 않으면 `None`)
    pub fn rs232(&self) -> Option<&crate::rs232::Rs232> {
        let n = self.cart_of(Mapper::Rs232)?;
        self.slots.carts[n].as_ref().map(|c| &c.rs)
    }
    /// RS-232C 카트리지 상태 (고칠 수 있게)
    pub fn rs232_mut(&mut self) -> Option<&mut crate::rs232::Rs232> {
        let n = self.cart_of(Mapper::Rs232)?;
        self.slots.carts[n].as_mut().map(|c| &mut c.rs)
    }
    /// RS-232C 로 받을 바이트 넣기 — 넣은 수 (9.0.23 `msx_rs232_in`, 카트리지가 없으면 0)
    pub fn rs232_in(&mut self, b: &[u8]) -> usize {
        self.rs232_mut().map_or(0, |r| r.rx_in(b))
    }
    /// RS-232C 로 보낸 바이트를 `out` 에 옮김 — 넘긴 수 (카트리지가 없으면 0)
    pub fn rs232_take(&mut self, out: &mut [u8]) -> usize {
        self.rs232_mut().map_or(0, |r| r.take_tx(out))
    }
    /// 네트워크 호스트를 끼운다(`None` = 떼어 냄 = 네트워크 없음, 9.0.23 `msx_net_host` + `netcard_set_host`). 상태 저장·불러오기에는 안 들어간다.
    pub fn set_net_host(&mut self, host: Option<&'a mut dyn NetHost>) {
        self.ext.net.host = host;
    }
    /// 켜 둔 네트워크 카트리지가 꺼진 무선인지 알림 (`Some(무선 스위치)` = 부팅 안내만, `None` = 보통). 프레임마다 불러도 됨
    pub fn set_net_offline(&mut self, wifi_on: Option<bool>) {
        match wifi_on {
            Some(on) => self.ext.net.offline.get_or_insert_with(Default::default).wifi_on = on,
            None => self.ext.net.offline = None,
        }
    }
    /// 꺼진 무선 카트리지의 롬이 부팅 중 F2 를 받았나
    pub fn net_boot_setup_pending(&self) -> bool {
        self.ext.net.offline.as_ref().is_some_and(|o| o.setup)
    }
    /// 그 설정 창을 닫았다
    pub fn net_boot_setup_closed(&mut self) {
        if let Some(o) = self.ext.net.offline.as_mut() {
            o.setup = false;
        }
    }
    /// 네트워크 롬의 글자 화면 설정 우편함 (F2)
    pub fn net_setup_term(&mut self) -> &mut crate::netcard::SetupTerm {
        &mut self.ext.net.card.term
    }
    /// 호스트가 끼워져 있나
    pub fn has_net_host(&self) -> bool {
        self.ext.net.host.is_some()
    }
    /// 호스트가 받은 자료·망 상태 변화를 알린다 (9.0.23 `msx_net_event` 의 `netcard_raise_irq` 부분). 인터럽트 선까지 맞추려면 [`net_event`] (자유 함수) 를 쓴다.
    pub fn net_event(&mut self) {
        self.ext.net.card.raise_irq();
    }
    /// 네트워크 카드의 `enabled` 를 켜진 네트워크 카트리지 유무에 맞춘다 (9.0.23 `msx_run_frame` 의 `m->net.enabled = io_cart(m, MAPPER_NET) >= 0` —
    /// 이 판은 유선·무선 두 카트리지가 함께 꽂힐 수 있어 그 가운데 켜진 것 하나가 있어야 함)
    fn update_net(&mut self) {
        self.ext.net.card.enabled = net_on_slot(self).is_some();
    }
    /// 켜진 네트워크 카트리지가 없으면(비었거나 빠짐) 첫 네트워크 카트리지를 켠다 — 꽂기·빼기·상태 불러오기의 기본. 셸이 [`net_select`] 로 다시 정한다
    fn net_default_on(&mut self) {
        if net_on_slot(self).is_none() {
            self.ext.net.on = self.cart_of(Mapper::Net).map(|s| s as u8);
        }
    }
    /// 상태를 불러온 뒤 (`state::load_machine` 끝): 9.0.23 은 저장 상태에 호스트 함수 주소·진행 중 명령이 들어 있어 불러온 뒤 `netcard_reset` + 호스트를 다시 붙인다
    /// (`msx_state_load`). 호스트는 `net_host` 가 그대로 가지고 있다. IRQ 선은 다음 `sync_int` 때 맞는다 (9.0.23 도 같음).
    pub(crate) fn state_fixup(&mut self) {
        self.lines_reset(); // 불러온 상태에는 줄 설정이 없으므로 남긴 값을 다시
        if let Some(y) = self.ext.y8960.as_mut() {
            y.fixup();
        }
        self.ext.net.card.reset();
        self.net_default_on(); // (불러온 슬롯 표는 꺼진 카트리지도 보이게 해 두었으므로 부른 쪽이 이어서 [`net_reapply`] 로 다시 숨김)
        self.update_net();
        if let Some(d) = self.ext.mm.mvs.as_deref_mut() {
            d.after_load(); // 9.0.23 msx_mvsnd_after_load: 그 위치에서 STOP
        }
        if let Some(e) = self.ext.mm.mp4e.as_deref_mut() {
            e.close();
        }
        if let Some(v) = self.ext.mm.mmv.as_deref_mut() {
            v.reset_v9(self.video.v9.as_mut()); // 9.0.23 msx_mvsnd_after_load: mmvid_reset
        }
        if let Some(u) = self.ext.mm.mmu.as_deref_mut() {
            u.reset();
        }
    }
    /// 9.0.23 `.sta` 를 가져온 뒤 소리 칩 (9.0.23 `msx_st_load` 의 `msx_state_fixup`·`msx_state_fixup_audio`·YRAM — 대조 점검 33번):
    /// 칩은 이 기계 것 그대로 두고, MSX-MUSIC 이 있으면 리셋한 뒤 레지스터 64 개(`OPLL` 덩이)를 다시 쓰고,
    /// MSX-AUDIO(9.0.23 은 한 대 = 자리 0)가 켜져 있고 파일에서도 켜져 있었으면(`audio_on`) 리셋한 뒤 20h~FFh·08h·01h 를(`Y895` 덩이) 쓰고 ADPCM 샘플 RAM 을(`YRAM`) 덮는다.
    /// 9.0.23 은 `audio_on` 이 꺼진 파일이면 칩을 끈다: 이 판은 슬롯 없는 자리(기종 내장)만 끈다 (카트리지가 가진 자리는 그 카트리지가 정함 — 상태 가져오기는 같은 카트리지일 때만 받으므로 어긋나지 않음)
    pub(crate) fn c_sound_fixup(&mut self, opll: &[u8; 64], y895: &[u8; 256], audio_on: bool, yram: Option<&[u8]>) {
        self.lines_reset();
        if self.opll_on() {
            let mu = &mut self.ext.music;
            mu.opll.reset(); // OPLL_reset
            mu.opll_quiet = 0;
            for (r, &v) in opll.iter().enumerate() {
                // OPLL_writeReg — 9.0.23 과 같이 0~3Fh 차례로: 거울 자리 19h~1Fh·29h~2Fh·39h~3Fh(저장 배열에서는 늘 0)가 10h~16h·20h~26h·30h~36h 를 다시 0 으로 덮는 것까지 같음
                mu.opll.write_reg(r as u32, v);
            }
            mu.alt.resync(&mu.opll);
        }
        let a = &mut self.ext.msx_audio[0];
        a.opl_pos = 0; // msx_audio_enable: y_pos = 0
        if !audio_on && a.slot.is_none() {
            a.opl_dev = false; // 9.0.23 msx_state_fixup_audio: 파일에서 꺼져 있으면 `msx_audio_enable(m, 0)`
        }
        if audio_on
            && a.on()
            && let Some(o) = a.opl.as_deref_mut()
        {
            o.reset(); // msx_audio_enable → OPL_reset
            for (r, &v) in y895.iter().enumerate().skip(0x20) {
                o.write_reg(r as u32, v);
            }
            o.write_reg(0x08, y895[0x08]);
            o.write_reg(0x01, y895[0x01]);
            if let Some(y) = yram
                && let Some(d) = o.adpcm_ram_mut().get_mut(..y.len())
            {
                d.copy_from_slice(y); // 9.0.23: s <= ys 일 때만
            }
        }
    }
    /// X86 Multimedia 장치를 처음 상태로 (9.0.23 `msx_reset` 의 하드 리셋 부분 — 카트리지를 뽑을 때도 [`eject_cart`])
    fn mmedia_reset(&mut self) {
        if let Some(d) = self.ext.mm.mvs.as_deref_mut() {
            d.reset(); // 9.0.23 msx_reset: mvsnd_reset (STOP·FIFO 비움·fps 15·음량 100)
        }
        if let Some(e) = self.ext.mm.mp4e.as_deref_mut() {
            e.close(); // mmvid_reset 안의 mp4p_close
        }
        if let Some(v) = self.ext.mm.mmv.as_deref_mut() {
            v.reset_v9(self.video.v9.as_mut()); // mmvid_reset (+ mmusb_reset): V9990 으로 내보내던 중이면 그 화면도 끔
        }
        if let Some(u) = self.ext.mm.mmu.as_deref_mut() {
            u.reset();
        }
    }

    /// 네트워크 카드에 `f` 를 적용한다 — 호스트가 없으면 [`NoHost`] (`with_scsi` 와 같은 방식)
    fn with_net<R>(&mut self, f: impl FnOnce(&mut NetCard, &mut dyn NetHost) -> R) -> R {
        let mut none = NoHost;
        let host: &mut dyn NetHost = match (self.ext.net.offline.as_mut(), self.ext.net.host.as_deref_mut()) {
            (Some(o), _) => o,
            (None, Some(h)) => h,
            (None, None) => &mut none,
        };
        f(&mut self.ext.net.card, host)
    }
    /// Sony HBI-55 SRAM 4 KiB (저장은 셸 몫 — 9.0.23 persist.c: `HBI-55.sram` 4096 바이트 원본 그대로, 내장 자리는 `HBI-55_builtin.sram`). 카트리지가 없으면 `None`.
    pub fn hbi55_sram(&self) -> Option<&[u8]> {
        let n = self.cart_of(Mapper::Hbi55)?;
        self.slots.carts[n].as_ref().map(|c| &c.hbi_sram[..])
    }
    /// HBI-55 SRAM 을 고친다 (저장 파일 불러오기용 — `dirty` 는 안 올림). 앞쪽 `data.len().min(4096)` 바이트만 덮음.
    pub fn hbi55_sram_load(&mut self, data: &[u8]) {
        if let Some(n) = self.cart_of(Mapper::Hbi55)
            && let Some(c) = self.slots.carts[n].as_mut()
        {
            let k = data.len().min(c.hbi_sram.len());
            c.hbi_sram[..k].copy_from_slice(&data[..k]);
        }
    }
    pub fn hbi55_sram_dirty(&self) -> bool {
        self.cart_of(Mapper::Hbi55).and_then(|n| self.slots.carts[n].as_ref()).is_some_and(|c| c.hbi_dirty)
    }
    pub fn clear_hbi55_sram_dirty(&mut self) {
        if let Some(n) = self.cart_of(Mapper::Hbi55)
            && let Some(c) = self.slots.carts[n].as_mut()
        {
            c.hbi_dirty = false;
        }
    }

    /// Beer IDE: C 아래 3비트 = 레지스터, PC7 = 0 읽기, PC6 = 0 쓰기 (9.0.23 `beer_port_c`)
    fn beer_port_c(&mut self) {
        let (v, md) = (self.media.beer_ppi[2], self.media.beer_ppi[3]);
        if md & 0x08 != 0 {
            return; // C 위가 입력이면 펄스 없음
        }
        let r = v & 7;
        if v & 0x80 == 0 {
            self.media.ide_word = if r != 0 { u16::from(self.ide_reg(r)) } else { self.with_ide(|ide, io| ide.read_data(io)) };
        }
        if v & 0x40 == 0 {
            let w = self.media.ide_word;
            if r != 0 {
                self.with_ide(|ide, io| ide.write_reg(r, w as u8, io));
            } else {
                self.with_ide(|ide, io| ide.write_data(w, io));
            }
        }
    }

    fn beer_read(&self, p: u8) -> u8 {
        let (a, b, c, md) = (self.media.beer_ppi[0], self.media.beer_ppi[1], self.media.beer_ppi[2], self.media.beer_ppi[3]);
        match p & 3 {
            0 => if md & 0x10 != 0 { self.media.ide_word as u8 } else { a },
            1 => if md & 0x02 != 0 { (self.media.ide_word >> 8) as u8 } else { b },
            2 => c,
            _ => md,
        }
    }

    fn beer_write(&mut self, p: u8, v: u8) {
        match p & 3 {
            0 => {
                self.media.beer_ppi[0] = v;
                if self.media.beer_ppi[3] & 0x10 == 0 {
                    self.media.ide_word = (self.media.ide_word & 0xFF00) | u16::from(v);
                }
            }
            1 => {
                self.media.beer_ppi[1] = v;
                if self.media.beer_ppi[3] & 0x02 == 0 {
                    self.media.ide_word = (self.media.ide_word & 0x00FF) | (u16::from(v) << 8);
                }
            }
            2 => {
                self.media.beer_ppi[2] = v;
                self.beer_port_c();
            }
            _ => {
                if v & 0x80 != 0 {
                    self.media.beer_ppi[3] = v;
                    self.beer_write(0, self.media.beer_ppi[0]);
                    self.beer_write(1, self.media.beer_ppi[1]);
                    self.beer_port_c();
                } else {
                    let k = 1u8 << ((v >> 1) & 7);
                    self.media.beer_ppi[2] = if v & 1 != 0 { self.media.beer_ppi[2] | k } else { self.media.beer_ppi[2] & !k };
                    self.beer_port_c();
                }
            }
        }
    }

    fn gide_read(&mut self, r: u8) -> u8 {
        match r {
            6 => self.media.gide_alt,
            7 => if self.media.ide.head() & 0x10 != 0 { 0xFE } else { 0xFD }, // 드라이브 주소: 고른 드라이브 비트 0
            8 => self.with_ide(|ide, io| ide.read_data8(io)),
            15 => {
                self.media.gide_alt = self.ide_reg(7);
                self.media.gide_alt
            }
            _ if r >= 9 => self.ide_reg(r - 8),
            _ => 0xFF,
        }
    }

    fn gide_write(&mut self, r: u8, v: u8) {
        match r {
            6 => {
                if v & 0x02 != 0 {
                    self.media.ide.reset();
                }
            }
            8 => self.with_ide(|ide, io| ide.write_data8(v, io)),
            _ if r >= 9 => self.with_ide(|ide, io| ide.write_reg(r - 8, v, io)),
            _ => {}
        }
    }

    /// 슬롯 칸마다 R800 접근 대기 (9.0.23 `r800_delay`, openMSX): 바깥 슬롯(1·2) 3 (짝수 클럭에 맞춘 뒤), 내장 RAM(3-0) 0, 내장 롬 1.
    /// DRAM 모드(S1990 레지스터 6 비트 6 = 0)면 BIOS·BASIC(0-0)·서브롬·한자 드라이버(3-1)는 RAM 에서 돌아 0.
    fn r800_delays_of(&self, mem: &MemoryMap<'_>) -> [u8; 4] {
        let mut out = [0u8; 4];
        for (page, o) in out.iter_mut().enumerate() {
            let (ps, ss) = mem.slot_of_page(page);
            let mut d = if ps == 1 || ps == 2 {
                3
            } else if ps == 3 && ss == 0 {
                0
            } else {
                1
            };
            if self.io.tr.cpu & 0x40 == 0 && page <= 1 && ((ps == 0 && ss == 0) || (ps == 3 && ss == 1)) {
                d = 0;
            }
            *o = d;
        }
        out
    }

    /// SFG 카트리지가 꽂혀 있는가
    fn sfg_on(&self) -> bool {
        self.cart_of(Mapper::Sfg).is_some()
    }

    /// 꽂힌 SFG 카트리지들의 칩 (카트리지 차례). 모든 카트리지는 독립된 공간이라(2026-11-28) 둘 꽂으면 칩도 둘
    fn sfgs(&mut self) -> impl Iterator<Item = &mut crate::spcart::Sfg> {
        self.slots.carts.iter_mut().flatten().filter(|c| c.mapper == Mapper::Sfg).map(|c| &mut c.sfg)
    }

    fn sfgs_ref(&self) -> impl Iterator<Item = &crate::spcart::Sfg> {
        self.slots.carts.iter().flatten().filter(|c| c.mapper == Mapper::Sfg).map(|c| &c.sfg)
    }

    /// 첫 SFG 카트리지의 YM2148 MIDI UART (MIDI 단자 — 셸이 보내기를 꺼내고 받기를 넣음). 없으면 `None`
    pub fn sfg_midi(&self) -> Option<&Ym2148> {
        self.sfgs_ref().next().map(|s| &s.sfg_midi)
    }

    /// [`Msx::sfg_midi`] 의 쓰기 길
    pub fn sfg_midi_mut(&mut self) -> Option<&mut Ym2148> {
        self.sfgs().next().map(|s| &mut s.sfg_midi)
    }

    /// Music Module 의 MC6850 MIDI UART (MIDI 단자) — MIDI 가 있는 첫 MSX-AUDIO 자리 것. 포트 00h~05h 가 고정이라
    /// 둘째 Music Module 의 UART 는 버스가 부딪혀 잇지 않는다(실기도 같이 못 씀). 없으면 `None`
    pub fn mm_midi(&self) -> Option<&Mc6850> {
        self.ext.msx_audio.iter().map(|a| &a.mm_midi).find(|u| u.present)
    }

    /// [`Msx::mm_midi`] 의 쓰기 길
    pub fn mm_midi_mut(&mut self) -> Option<&mut Mc6850> {
        self.ext.msx_audio.iter_mut().map(|a| &mut a.mm_midi).find(|u| u.present)
    }

    /// SFG 타이머 IRQ 선: 어느 SFG 카트리지든 YM2151 타이머가 IRQ 를 내면 (카트리지들의 /INT 는 한 선에 묶임)
    fn sfg_opm_irq(&self) -> bool {
        self.sfgs_ref().any(|s| s.opm.irq())
    }

    /// SFG MIDI IRQ 선 (위와 같이 묶음)
    fn sfg_midi_irq(&self) -> bool {
        self.sfgs_ref().any(|s| s.sfg_midi.irq())
    }

    /// IM 2 응답 벡터 (9.0.23 `sync_int`): IRQ 를 내는 첫 SFG 카트리지(없으면 첫 SFG)가 데이터 버스를 몬다 —
    /// 그 카트리지의 YM2148 MIDI IRQ 면 3FF3h 벡터, 아니면 3FF4h 의 YM2151 벡터. 카트리지 하나면 9.0.23 과 같음
    fn sfg_int_vec(&self) -> u8 {
        self.sfgs_ref().find(|s| s.irq()).or_else(|| self.sfgs_ref().next()).map_or(0xFF, crate::spcart::Sfg::int_vec)
    }

    /// 카트리지 `n` 의 SFG 칩
    fn sfg_at(&mut self, n: usize) -> Option<&mut crate::spcart::Sfg> {
        self.slots.carts[n].as_mut().filter(|c| c.mapper == Mapper::Sfg).map(|c| &mut c.sfg)
    }

    /// SFG 레지스터 읽기 (9.0.23 `sfg_read`, 카트리지 `n` 의 칩): 0·1 = YM2151 상태, 5·6 = YM2148 받은 자료·상태, 그 밖(키보드)은 FFh
    fn sfg_read(&mut self, c: &mut Ctx<'_, '_>, n: usize, r: u16) -> u8 {
        let Some(s) = self.sfg_at(n) else { return 0xFF };
        match r {
            0 | 1 => {
                s.sync(c.now);
                s.opm.status()
            }
            5 | 6 => {
                let v = s.sfg_midi.read(c.now.get(), r as u8);
                c.irq.set(IrqLine::SfgMidi, self.sfg_midi_irq());
                *c.int_vec = self.sfg_int_vec();
                v
            }
            _ => 0xFF,
        }
    }

    /// SFG 레지스터 쓰기 (9.0.23 `sfg_write`, 카트리지 `n` 의 칩): 0·1 = YM2151, 4 = IM 2 벡터(IRQ 선·벡터는 다음 `sync_irq` 가 반영)
    fn sfg_write(&mut self, c: &mut Ctx<'_, '_>, n: usize, r: u16, v: u8) {
        if r < 2 && self.sound.gate.muted(Ch::Sfg) {
            self.sound.gate.watch(Ch::Sfg, r as u8, v);
        }
        let fs = self.frame_start;
        let Some(s) = self.sfg_at(n) else { return };
        match r {
            0 | 1 => {
                s.sync(c.now);
                s.opm.write(r as u8, v);
                c.irq.set(IrqLine::Opm, self.sfg_opm_irq());
            }
            4 => {
                s.sfg_vec = v;
                *c.int_vec = self.sfg_int_vec();
            }
            3 | 5 | 6 => {
                // YM2148 MIDI UART (벡터·보내기·명령)
                s.sfg_midi.write(c.now.get(), fs.get(), r as u8, v);
                c.irq.set(IrqLine::SfgMidi, self.sfg_midi_irq());
                *c.int_vec = self.sfg_int_vec();
            }
            _ => {} // 2 = 키보드 행(없음)
        }
    }

    /// MoonSound 가 켜져 있는가: 기종에 장치가 있고 웨이브 롬·램이 끼워져 있다 (9.0.23 `ms_on`: 롬이 있을 때만)
    fn ms_on(&self) -> bool {
        self.ms_installed() && !self.ext.moon.sw_off
    }

    fn ms_installed(&self) -> bool {
        self.ext.moon.moon_dev && !self.ext.moon.moon_rom.is_empty() && self.ext.moon.moon_ram.is_some()
    }

    /// 지금 시각까지 48 kHz 소리를 만들어 둔다 (9.0.23 `ms_sync`)
    fn ms_sync(&mut self, now: Cycles) {
        if !self.ms_on() {
            return;
        }
        let target = (now - self.frame_start).mul_div(u64::from(SAMPLE_RATE_HZ), MSX_CLOCK_HZ).min(self.ext.moon.ms_buf.len() as u64) as usize;
        while self.ext.moon.ms_pos < target {
            self.ms_make_sample();
        }
    }

    fn ms_make_sample(&mut self) {
        let Some(ram) = self.ext.moon.moon_ram.as_deref_mut() else { return };
        let mem = Opl4Mem { rom: self.ext.moon.moon_rom, ram };
        let (v, l, r) = self.ext.moon.opl4.calc48_stereo(&mem);
        self.ext.moon.ms_buf[self.ext.moon.ms_pos] = v.clamp(-32768, 32767) as i16;
        self.ext.moon.ms_buf_l[self.ext.moon.ms_pos] = l.clamp(-32768, 32767) as i16;
        self.ext.moon.ms_buf_r[self.ext.moon.ms_pos] = r.clamp(-32768, 32767) as i16;
        self.ext.moon.ms_pos += 1;
    }

    /// Y8960 카트리지가 꽂혀 있고 칩이 끼워져 있는가
    pub fn y8960_on(&self) -> bool {
        self.ext.y8960.is_some() && self.cart_of(Mapper::Y8960).is_some()
    }

    /// Makoto 가 켜져 있는가: `enable_makoto` 로 켰고 ADPCM-B 램이 끼워져 있다 (9.0.23 `mk.on`)
    fn makoto_on(&self) -> bool {
        self.ext.makoto.present() && !self.ext.makoto.sw_off
    }

    /// 지금 CPU 시각까지 Makoto 칩을 돌려 둔다 (읽기·쓰기 전에 불러 시간이 맞게) — 9.0.23 `mk_sync`
    fn mk_sync(&mut self, now: Cycles) {
        if self.makoto_on() {
            self.ext.makoto.sync((now - self.frame_start).get());
        }
    }

    /// MIDI 바이트를 소프트웨어 GM 음원(GT 인스턴스)에 먹인다 — 껍데기가 프레임마다 MIDI 단자에서 비운 바이트를 넣는다(USB MIDI 장치가 없을 때). 음원이 없으면 0.
    pub fn gm_midi(&mut self, bytes: &[u8]) -> usize {
        self.midi_home();
        match self.midi_engine() {
            MidiEngine::None => 0,
            MidiEngine::Gm => {
                let Some(g) = self.ext.synth.gm.as_deref_mut() else { return 0 };
                for &b in bytes {
                    g.midi(crate::gmsynth::GM_INST_SOLO, b);
                }
                bytes.len()
            }
            MidiEngine::Mt32 => {
                if let Some(s) = self.ext.synth.mt32.as_deref_mut() {
                    s.parse_stream(bytes);
                }
                if let Some(c) = self.ext.synth.cm.as_deref_mut() {
                    for &b in bytes {
                        let _ = c.midi_in(b);
                    }
                }
                bytes.len()
            }
            MidiEngine::Sc55 => {
                if let Some(s) = self.ext.synth.sc55.as_deref_mut() {
                    for &b in bytes {
                        s.midi(b);
                    }
                }
                self.ext.synth.sc_quiet = 0;
                bytes.len()
            }
        }
    }

    /// 지금 실제로 소리를 내는 음원: 고른 방식이 롬 음원이고 열려 있으면 그것, 아니면 FM·SoundFont 인스턴스(없으면 아무것도 없음). 끔이면 없음.
    pub fn midi_engine(&self) -> MidiEngine {
        self.ext.synth.engine()
    }

    /// MIDI 전면창이 GS 롬 음원(SC-55·SC-88 계열)의 전면 단추 눌림 판을 보낸다 (눌린 단추의 `1 << 번호` 합, 0 = 모두 뗌. 번호는 모델마다 다름 — `gs::GsSynth::set_buttons`).
    /// 바로 넣지 않고 대기열에 쌓았다가 다음 프레임 맨 앞에서 한 판씩 넣는다 (소리 계산 중인 일꾼을 건드리지 않고, 프레임 경계에서만 바뀌므로 결과가 정해져 있다).
    /// 쌓았으면 true. GS 음원이 없거나 같은 판이 거듭 오면 false.
    pub fn midi_buttons(&mut self, mask: u32) -> bool {
        let sy = &mut self.ext.synth;
        (sy.sc55.is_some() || sy.away) && sy.btn.push(mask) // 음원이 일꾼에 가 있어도(`away`) 쌓아 두면 다음에 맡길 때 넣는다
    }

    /// MIDI 전면창이 MT-32(Munt)의 앞면 단추 판을 보낸다 (`mt32::panel::bit` 번호, 0 = 모두 뗌). [`Msx::midi_buttons`] 처럼 쌓았다가 다음 프레임 경계에서 넣는다.
    /// 쌓았으면 true. MT-32 가 없거나 같은 판이 거듭 오면 false
    pub fn midi_mt32_buttons(&mut self, mask: u32) -> bool {
        let sy = &mut self.ext.synth;
        (sy.mt32.is_some() || sy.away) && sy.mt_btn.push(mask)
    }

    /// MIDI 음원 객체를 이 코어로 되찾는다 — 일꾼에 맡겨 둔 합성(`Fork::spawn`)이 있으면 끝나기를 **기다린** 뒤 음원들을 돌려받는다 (없으면 아무 일도 안 함).
    /// 롬을 바꾸거나 음원을 꽂고 빼거나 설정을 적용하거나 상태를 저장·불러오거나 기계를 바꾸거나 끝내기 전에 부른다 — 음원을 직접 만지는 곳은 모두 먼저 이것을.
    /// 프레임 중에 자주 부르면 MSX 가 기다리게 되므로 쓰지 않는다 (프레임 중에는 `midi_feed`·`midi_buttons` 처럼 쌓아 두는 길만).
    pub fn midi_home(&mut self) {
        let f = self.ext.fork.0;
        self.ext.synth.reclaim(f);
    }

    /// 전면창이 열려 있으면 켠다: 음원이 일꾼에 가 있는 동안에도 읽을 수 있게 GS 음원 값 사본을 판마다 받는다 (꺼 두면 사본을 안 만들어 일꾼 부담이 없다)
    pub fn midi_mirror(&mut self, on: bool) {
        self.ext.synth.want_mirror = on;
    }

    /// MIDI 단자 `src`(`mididev::MDP_*`)가 보낸 (바이트, 프레임 안 CPU 시각)들 — 꽂힌 기계들에게 나눈다 (9.0.23 `midibus_feed`).
    /// 바깥 기계(USB·녹음기) 몫은 기계 큐에 쌓이고 껍데기가 `midibus.take` 로 가져간다. 기계 틀이 없으면 예전처럼 [`Msx::gm_midi`].
    pub fn midi_feed(&mut self, bytes: &[(u8, u32)], src: u8) {
        self.midi_feed_sel(bytes, src, None);
    }

    /// 기계 `i` 한 대에만 시각 붙은 바이트를 보낸다 (전면창 파일 연주 — 받는 채널·단자 가르기를 거치지 않음). 시각은 [`Msx::midi_feed`] 와 같은 프레임 안 MSX 클록.
    /// 기계 틀이 없으면 소프트웨어 음원 한 대에 (그때 `i` 는 보지 않음)
    pub fn midi_dev_feed(&mut self, i: usize, bytes: &[(u8, u32)]) {
        self.midi_feed_sel(bytes, crate::mididev::MDP_ANY, Some(i));
    }

    fn midi_feed_sel(&mut self, bytes: &[(u8, u32)], src: u8, only: Option<usize>) {
        // 소리 빔 감시: 이번 프레임에 들어온 바이트·노트 온
        let gw = &mut self.ext.synth.gw;
        gw.bytes = gw.bytes.saturating_add(bytes.len() as u32);
        gw.note_on = gw.note_on.saturating_add(bytes.iter().filter(|&&(b, _)| b & 0xF0 == 0x90).count() as u32);
        // 기계 틀이 없을 때의 소프트웨어 음원 한 대는 단자 스위치(꺼짐)를 따름. 틀이 있으면 틀이 단자별로 거른다 (`MidiBus::feed`)
        if self.ext.synth.midibus.is_none() && src < 8 && self.ext.synth.jack_off >> src & 1 != 0 {
            return;
        }
        let Some(bus) = self.ext.synth.midibus.as_deref_mut() else {
            for &(b, t) in bytes {
                // MT-32 는 프레임 안 시각을 살려 넘김 (다른 음원은 아직 프레임 단위)
                let sy = &mut self.ext.synth;
                match sy.engine() {
                    MidiEngine::Mt32 => {
                        if let Some(s) = sy.mt32.as_deref_mut() {
                            s.parse_stream_at(&[b], mt32_ahead(t));
                        }
                        if let Some(c) = sy.cm.as_deref_mut() {
                            let _ = c.midi_in(b);
                        }
                    }
                    // GM·SC-55 는 쌓아 두었다가 다음 렌더에서 시각 자리에 (가득 차면 바로)
                    MidiEngine::Gm if sy.pend.push(b, t, crate::gmsynth::GM_INST_SOLO as u8) => {}
                    MidiEngine::Sc55 if sy.pend.push(b, t, PEND_SC55) => sy.sc_quiet = 0,
                    _ => {
                        self.gm_midi(&[b]);
                    }
                }
            }
            return;
        };
        let (mut gm, mut sc, eng) = (self.ext.synth.gm.as_deref_mut(), self.ext.synth.sc55.as_deref_mut(), self.ext.synth.midi_dev_eng);
        let away = self.ext.synth.away;
        let mut dropped = 0u32;
        let pend = &mut self.ext.synth.pend;
        let lm = &mut self.ext.synth.lines;
        // MT-32 엔진은 하나 — 바이트마다 MSX 가 보낸 시각(프레임 안)을 붙여 흐름 해석기에 (프레임 경계에 음이 몰리지 않게)
        let mut mt = self.ext.synth.mt32.as_deref_mut();
        let mut cm = self.ext.synth.cm.as_deref_mut();
        let mut sc_hit = false;
        for &(b, t) in bytes {
            let ahead = mt32_ahead(t);
            let mut to = |i: usize, x: u8| {
                let e = eng.get(i).copied().unwrap_or(MidiEngine::None);
                let x = lm.filter(i, x); // 세부 믹서 (모두 켜짐·100 이면 그대로)
                match e {
                    // GM·SC-55 는 쌓아 두었다가 다음 렌더에서 시각 자리에 넣음 (가득 차면 바로 — 음원이 일꾼에 가 있으면 넣을 곳이 없어 버림)
                    MidiEngine::Gm => {
                        if !(i < usize::from(PEND_SC55) && pend.push(x, t, i as u8)) {
                            if let Some(g) = gm.as_deref_mut() {
                                g.midi(i, x);
                            } else if away {
                                dropped += 1;
                            }
                        }
                    }
                    MidiEngine::Mt32 => {
                        // 음원이 일꾼에 가 있으면(mt·cm 가 비어 있음) 같은 시각 정보를 붙여 쌓아 두었다가 일꾼이 렌더 앞에서 넣는다
                        if away {
                            if !pend.push(x, t, PEND_MT32) {
                                dropped += 1;
                            }
                        } else {
                            if let Some(s) = mt.as_deref_mut() {
                                s.parse_stream_at(&[x], ahead);
                            }
                            if let Some(c) = cm.as_deref_mut() {
                                let _ = c.midi_in(x);
                            }
                        }
                    }
                    MidiEngine::Sc55 => {
                        if !pend.push(x, t, PEND_SC55) {
                            if let Some(s) = sc.as_deref_mut() {
                                s.midi(x);
                            } else if away {
                                dropped += 1;
                            }
                        }
                        sc_hit = true;
                    }
                    MidiEngine::None => {}
                }
            };
            match only {
                // 한 대만: 소프트웨어 기계는 그 음원에, 바깥 기계(USB·녹음기)는 그 기계 큐에
                Some(i) if i < bus.n => {
                    if bus.dev[i].active {
                        to(i, b);
                    } else {
                        let _ = bus.push_dev(i, &[b], t);
                    }
                }
                Some(_) => {}
                None => bus.feed(b, t, src, &mut to),
            }
        }
        // 한 대에 바로 넣었으면 그 기계가 마지막으로 본 상태를 모른다고 적는다 — 다음 MSX 자료 바이트 앞에 상태를 다시 붙이게 (2026-12-13 점검 4번)
        if let Some(i) = only
            && i < bus.n
        {
            bus.dev[i].forget_run();
        }
        if sc_hit {
            self.ext.synth.sc_quiet = 0;
        }
        self.ext.synth.pipe_stat.dropped = self.ext.synth.pipe_stat.dropped.saturating_add(dropped);
        self.line_midi_flush();
    }

    /// 이번 프레임에 MSX 가 UART(MSX-MIDI·SFG·Music Module)로 보낸 바이트를 꽂힌 기계들에게. 기계 틀이 없으면 아무 일도 안 함
    /// (그때는 껍데기가 USB MIDI 로 바로 내보내거나 소프트웨어 음원에 넣음)
    fn feed_uarts(&mut self) {
        if self.ext.synth.midibus.is_none() {
            return;
        }
        let mut mb = [(0u8, 0u32); 64];
        for src in [crate::mididev::MDP_MSXMIDI, crate::mididev::MDP_SFG, crate::mididev::MDP_MM] {
            if src == crate::mididev::MDP_MSXMIDI && !self.io.midi.on {
                continue;
            }
            loop {
                let n = match src {
                    crate::mididev::MDP_MSXMIDI => self.io.midi.take(&mut mb),
                    crate::mididev::MDP_SFG => self.sfg_midi_mut().filter(|u| u.present).map_or(0, |u| u.take(&mut mb)),
                    _ => self.mm_midi_mut().filter(|u| u.present).map_or(0, |u| u.take(&mut mb)),
                };
                if n > 0 {
                    self.ext.synth.uart_fed = self.ext.synth.uart_fed.saturating_add(n as u32);
                    self.midi_feed(&mb[..n], src);
                }
                if n < mb.len() {
                    break;
                }
            }
        }
    }

    /// 꽂힌 MIDI 기계 모두에 "모든 음 끄기"(채널마다 서스테인 끔·소리 끔·노트 끔)를 보낸다 — 하드 리셋·기종 바꾸기 앞에.
    /// 기계 틀이 없거나 기계가 없으면 아무 일도 안 함. 읽는 중인 음원은 건너뜀(`midi_dev_send` 가 거짓).
    pub fn midi_silence(&mut self) {
        let n = self.ext.synth.midibus.as_deref().map_or(0, |b| b.n);
        if n == 0 {
            return;
        }
        let mut bytes = [0u8; 16 * 9];
        let mut k = 0;
        crate::smf::all_off(&mut |m: &[u8]| {
            bytes[k..k + m.len()].copy_from_slice(m);
            k += m.len();
        });
        for i in 0..n {
            let _ = self.midi_dev_send(i, &bytes[..k]);
        }
    }

    /// 기계 `i` 한 대에만 바이트를 보낸다 (9.0.23 `gmi_midi` — MIDI 탭의 시험음). 받는 채널·단자 가르기를 거치지 않는다.
    /// 소프트웨어 기계는 지금 그 기계의 음원에, 바깥 기계(USB·녹음기)는 그 기계 큐에 쌓는다. 소리 낼 수 없으면(기계 없음·음원 없음·롬 읽는 중) `false`.
    pub fn midi_dev_send(&mut self, i: usize, bytes: &[u8]) -> bool {
        self.midi_home();
        let Some(bus) = self.ext.synth.midibus.as_deref_mut() else { return false };
        if i >= bus.n {
            return false;
        }
        if !bus.dev[i].active {
            return bus.push_dev(i, bytes, 0);
        }
        bus.dev[i].forget_run(); // 바로 넣은 바이트로 음원의 달리는 상태가 바뀜 — 다음 MSX 자료 바이트 앞에 상태를 다시 붙이게 (점검 4번)
        match self.ext.synth.midi_dev_eng[i] {
            MidiEngine::Gm => match self.ext.synth.gm.as_deref_mut() {
                Some(g) => {
                    for &x in bytes {
                        g.midi(i, x);
                    }
                    true
                }
                None => false,
            },
            MidiEngine::Mt32 => {
                if let Some(c) = self.ext.synth.cm.as_deref_mut() {
                    for &b in bytes {
                        let _ = c.midi_in(b);
                    }
                }
                self.ext.synth.mt32.as_deref_mut().is_some_and(|s| {
                    s.parse_stream(bytes);
                    true
                })
            }
            MidiEngine::Sc55 => match self.ext.synth.sc55.as_deref_mut() {
                Some(s) => {
                    for &x in bytes {
                        s.midi(x);
                    }
                    self.ext.synth.sc_quiet = 0;
                    true
                }
                None => false,
            },
            MidiEngine::None => false,
        }
    }

    /// 꽂힌 기계마다 소리 낼 음원을 정한다 (9.0.23 `midi_synth_apply`): 기계 i = 음원 인스턴스 i. MT-32·SC-55 롬 음원은 엔진이 하나씩이라
    /// 그 종류 첫 기계만 롬 음원, 롬이 없거나 둘째부터는 FM. SoundFont 는 칸에 없으면 FM. GT 기종이면 내장 기본 음원(인스턴스 4)도 켬.
    /// 새로 켜졌거나 음원이 바뀐 기계에는 곡이 보낸 설정을 다시 보낸다 (5.3.49 `midibus_replay`). 기계를 꽂거나 뺀 뒤·롬을 넣은 뒤 부를 것.
    pub fn midi_apply(&mut self) {
        self.midi_apply_inner();
        self.ext.synth.level_refresh(); // 기계마다 정한 음원에 맞춰 소리 크기 맞춤 배수도 (음원은 이 코어에 있음 — 위에서 `midi_home`)
        self.ext.synth.lines.resend(); // 새로 켜진 음원에 세부 믹서의 채널 음량
        self.line_midi_flush();
    }

    fn midi_apply_inner(&mut self) {
        use crate::gmsynth::{GM_INST_SOLO, GmMode};
        use crate::mididev::{MDK_GS, MIDI_DEV_MAX};
        self.midi_home();
        (self.ext.synth.shed, self.ext.synth.cost, self.ext.synth.over) = (false, 0, 0); // 설정을 바꿨으니 다시 시도
        let mt_ok = self.ext.synth.mt32.as_deref().is_some_and(|s| s.is_open());
        let sc_ok = self.ext.synth.sc55.as_deref().is_some_and(|s| s.ready());
        // 마스터님 2026-12-11·12: turbo R GT 에는 내장 MIDI 음원이 없다 — MSX-MIDI 표준 인터페이스는 카트리지처럼 MIDI 창에서 기계를 꽂아야 소리가 난다 (9.0.23 의 GT 기본 음원 코드는 지움)
        let wait = self.ext.synth.midi_wait;
        // 읽는 동안 기다리는 것은 아직 음원이 없는 기계만 — 이미 켜진 롬 음원·읽어 둔 SoundFont 는 다른 음원을 읽는 동안에도 그대로 소리 낸다
        // (2026-12-28: 전에는 무엇을 읽든 롬·SoundFont 기계가 모두 무음이 되고 끝나면 초기화됐음)
        let sf_ok = self.ext.synth.gm.as_deref().is_some_and(|g| g.sf2_presets(0) > 0 || g.sf2_presets(1) > 0);
        let Some(bus) = self.ext.synth.midibus.as_deref_mut() else { return };
        bus.jack_off = self.ext.synth.jack_off;
        let moved = core::mem::take(&mut bus.moved); // 자리가 바뀐 칸: 음원을 비우고 곡 설정을 다시 보낸다
        let before = self.ext.synth.midi_dev_eng;
        let mut gm_before = [GmMode::Off; MIDI_DEV_MAX];
        let mut new = [MidiEngine::None; MIDI_DEV_MAX];
        let (mut mt_used, mut sc_used) = (false, false);
        for i in 0..MIDI_DEV_MAX {
            let d = bus.devs().get(i);
            let want = d.map_or(GmMode::Off, |d| d.gm_mode());
            let (eng, gm_want) = match want {
                GmMode::Off => (MidiEngine::None, GmMode::Off),
                // 롬·SoundFont 를 읽는 동안은 소리 없이 대기 (읽기가 끝나면 껍데기가 `midi_wait` 를 끄고 다시 부름)
                GmMode::Mt32 if wait && !mt_ok => (MidiEngine::None, GmMode::Off),
                GmMode::Sc55 if wait && !sc_ok => (MidiEngine::None, GmMode::Off),
                GmMode::Sf2 if wait && !sf_ok => (MidiEngine::None, GmMode::Off),
                GmMode::Mt32 if mt_ok && !mt_used => {
                    mt_used = true;
                    (MidiEngine::Mt32, GmMode::Off)
                }
                GmMode::Sc55 if sc_ok && !sc_used => {
                    sc_used = true;
                    (MidiEngine::Sc55, GmMode::Off)
                }
                GmMode::Mt32 | GmMode::Sc55 => (MidiEngine::Gm, GmMode::Fm), // 고른 롬 음원이 안 되면 FM (9.0.23)
                m => (MidiEngine::Gm, m),
            };
            new[i] = eng;
            if let Some(g) = self.ext.synth.gm.as_deref_mut() {
                gm_before[i] = g.mode(i);
                if moved >> i & 1 != 0 {
                    g.reset(i); // 옛 주인의 울리던 음·음색을 지움
                }
                let gs = d.is_some_and(|d| d.kind == MDK_GS);
                // GS 기계 = 자기 SoundFont 칸(1, 없으면 칸 0), 리듬 파트 SysEx 받음
                let slot = if gs && g.sf2_presets(1) > 0 { 1 } else { 0 };
                g.set_sf(i, slot, gs);
                g.set_mode(i, gm_want);
            } else if eng == MidiEngine::Gm {
                new[i] = MidiEngine::None;
            }
        }
        if let Some(g) = self.ext.synth.gm.as_deref_mut() {
            // 틀 없는 소프트웨어 음원 칸은 기계 틀이 있으면 쉰다
            g.set_sf(GM_INST_SOLO, 0, false);
            g.set_mode(GM_INST_SOLO, GmMode::Off);
        }
        self.ext.synth.midi_dev_eng = new;
        for (i, &e) in new.iter().enumerate() {
            let gm_now = self.ext.synth.gm.as_deref().map_or(GmMode::Off, |g| g.mode(i));
            if e == MidiEngine::None || (e == before[i] && gm_now == gm_before[i] && moved >> i & 1 == 0) {
                continue;
            }
            if e == MidiEngine::Mt32
                && let Some(s) = self.ext.synth.mt32.as_deref_mut()
            {
                s.parse_stream(&[0xF0, 0x41, 0x10, 0x16, 0x12, 0x7F, 0x00, 0x00, 0x00, 0x01, 0xF7]); // 모든 값 초기화 (9.0.23 `mt32w_reset`)
                mt32_rev_apply(s, self.ext.synth.fx.mt_rev); // 리셋 뒤 시작 리버브 (`rev_apply`)
            }
            let Some(bus) = self.ext.synth.midibus.as_deref_mut() else { return };
            let (mut gm, mut mt, mut sc) = (self.ext.synth.gm.as_deref_mut(), self.ext.synth.mt32.as_deref_mut(), self.ext.synth.sc55.as_deref_mut());
            let mut cm = self.ext.synth.cm.as_deref_mut(); // CM-64: PCM 쪽(채널 11~16)도 같은 다시 보내기를 받는다 (2026-12-28)
            let (mut b, mut k) = ([0u8; 256], 0usize); // MT-32 흐름 해석기에는 모아서
            let lm = &mut self.ext.synth.lines;
            bus.replay(i, &mut |_, x| {
                let x = lm.filter(i, x);
                match e {
                MidiEngine::Gm => {
                    if let Some(g) = gm.as_deref_mut() {
                        g.midi(i, x);
                    }
                }
                MidiEngine::Mt32 => {
                    if k == b.len() {
                        if let Some(s) = mt.as_deref_mut() {
                            s.parse_stream(&b);
                        }
                        k = 0;
                    }
                    b[k] = x;
                    k += 1;
                    if let Some(c) = cm.as_deref_mut() {
                        let _ = c.midi_in(x);
                    }
                }
                MidiEngine::Sc55 => {
                    if let Some(s) = sc.as_deref_mut() {
                        s.midi(x);
                    }
                }
                MidiEngine::None => {}
                }
            });
            if k > 0
                && let Some(s) = mt
            {
                s.parse_stream(&b[..k]);
            }
        }
    }

    /// MIDI OUT 단자 `jack`(`mididev::MDP_*`)이 켜져 있는가 (기본 켬 — 단자가 실제로 있는지는 [`midi_jacks`])
    pub fn midi_jack_on(&self, jack: u8) -> bool {
        jack >= 8 || self.ext.synth.jack_off >> jack & 1 == 0
    }

    /// MIDI OUT 단자를 켜거나 끈다 (MIDI 창의 단자 스위치). 끄는 순간 그 단자로 울리던 소리가 남지 않게 16 채널에 "모든 소리 끔"(CC 120)·"모든 음 끔"(CC 123)을 먼저 보낸다.
    /// (`MidiBus::clear` 는 틀을 비워도 `jack_off` 를 건드리지 않고, 틀이 새로 붙으면 [`Msx::midi_apply`] 가 값을 넣는다)
    /// 소리·MSX 실행에는 영향 없음 (바이트를 기계로 나누는 입구에서만 거른다)
    pub fn set_midi_jack(&mut self, jack: u8, on: bool) {
        if jack >= 8 || self.midi_jack_on(jack) == on {
            return;
        }
        if !on {
            let mut w = [(0u8, 0u32); 96];
            for ch in 0..16u8 {
                let k = usize::from(ch) * 6;
                // [B0+ch 78 00] [B0+ch 7B 00] — 상태 바이트를 매번 다시 보냄 (러닝 스테이터스에 기대지 않음)
                w[k] = (0xB0 | ch, 0);
                w[k + 1] = (0x78, 0);
                w[k + 2] = (0, 0);
                w[k + 3] = (0xB0 | ch, 0);
                w[k + 4] = (0x7B, 0);
                w[k + 5] = (0, 0);
            }
            self.midi_feed(&w, jack);
        }
        self.ext.synth.jack_off = if on { self.ext.synth.jack_off & !(1 << jack) } else { self.ext.synth.jack_off | 1 << jack };
        if let Some(b) = self.ext.synth.midibus.as_deref_mut() {
            b.jack_off = self.ext.synth.jack_off;
        }
    }

    /// 없어진 단자(카트리지를 뺌·기종을 바꿈)의 "꺼 둠" 표시를 지운다 — 다시 꽂으면 켜진 채로 시작. 껍데기가 MIDI 창 값을 채울 때마다 부른다
    pub fn midi_jacks_prune(&mut self) {
        let keep = (midi_jacks(self) & 7) as u8;
        let off = self.ext.synth.jack_off & keep;
        if off != self.ext.synth.jack_off {
            self.ext.synth.jack_off = off;
            if let Some(b) = self.ext.synth.midibus.as_deref_mut() {
                b.jack_off = off;
            }
        }
    }

    /// FS-CA1 카트리지(슬롯 `slot`)인가
    fn fsca1_at(&self, slot: Option<u8>) -> Option<&Cart> {
        slot.and_then(|n| self.slots.carts.get(usize::from(n))?.as_ref()).filter(|c| c.mapper == Mapper::FsCa1)
    }

    /// MSX-AUDIO 자리 `k` 가 지금 받는 포트 묶음 (비트 0 = C0h·C1h, 비트 1 = C2h·C3h). FS-CA1 카트리지는 그 메모리 7FFFh 의 비트 1~0
    /// (실기·openMSX `PanasonicAudioPeriphery::setIOPorts`: 00 = 끔, 01 = C0h~C1h, 10 = C2h~C3h, 11 = 둘 다 — 9.0.23 `ca1_off` 는 비트 0 만)
    fn ma_ports(&self, k: usize) -> u8 {
        let a = &self.ext.msx_audio[k];
        if !a.on() {
            return 0;
        }
        self.fsca1_at(a.slot).map_or(a.ports, |c| c.scc_mode & 3)
    }

    /// I/O 사슬에 둘 MSX-AUDIO 포트인가: 켜진 자리의 포트 묶음 (FS-CA1 은 7FFFh 로 바뀌므로 두 묶음 모두 — 고른 묶음이 아니면 읽기 FFh)
    fn ma_owns(&self, p: u8) -> bool {
        let bit = 1u8 << ((p >> 1) & 1);
        (0xC0..=0xC3).contains(&p) && self.ext.msx_audio.iter().any(|a| a.installed() && if self.fsca1_at(a.slot).is_some() { true } else { a.ports & bit != 0 })
    }

    /// MSX-MUSIC 이 있는가: 기종 내장(포트 7Ch·7Dh) 또는 FM-PAC 카트리지 (9.0.23 `opll_update_on`)
    fn opll_on(&self) -> bool {
        match self.ext.music.force {
            1 => false,
            2 => true,
            _ => self.ext.music.opll_dev || self.cart_of(Mapper::FmPac).is_some(),
        }
    }

    /// 기종 내장 Y8960 이 켜져 있는가
    fn y8960_builtin(&self) -> bool {
        self.ext.y8960.as_ref().is_some_and(|y| y.core.builtin)
    }

    /// 본체 OPLL 칩이 도는가: MSX-MUSIC 이 있어도 내장 Y8960 의 OPLL-EX 가 대신하면 아님 (FM-PAC 카트리지의 칩은 이것)
    fn main_opll_on(&self) -> bool {
        self.opll_on() && !(self.y8960_builtin() && self.cart_of(Mapper::FmPac).is_none())
    }

    fn opll_write(&mut self, port: u32, v: u8) {
        if self.sound.gate.muted(Ch::Mm) && self.opll_on() {
            self.sound.gate.watch(Ch::Mm, port as u8, v); // FM-PAC 메모리 쓰기 길
        }
        if self.main_opll_on() {
            self.ext.music.opll.write_io(port, v);
            self.ext.music.alt.write_io(port, v);
            self.ext.music.opll_quiet = 0;
        }
    }

    /// 카트리지가 바뀐 뒤 `ide_compat` 를 다시 정한다
    fn update_sfg(&mut self, now: Cycles) {
        // SFG 카트리지마다 (칩은 그 카트리지 안 — 꽂을 때 새 칩, 뽑으면 함께 사라짐)
        for c in self.slots.carts.iter_mut().flatten().filter(|c| c.mapper == Mapper::Sfg) {
            let s = &mut c.sfg;
            if !s.sfg_active {
                s.opm_t = now;
            }
            // SFG-01(16 KiB) = YM2151(OPM), 그 밖(SFG-05) = YM2164(OPP)
            s.opm.opp = c.size != 16384;
            s.sfg_active = true;
            s.sfg_midi.present = true;
        }
    }

    fn update_ide_compat(&mut self) {
        self.media.ide_compat = self.slots.carts.iter().flatten().any(|c| matches!(c.mapper, Mapper::Sunrise | Mapper::Vhd));
        if !self.media.ide_compat {
            self.media.chput_n = 0;
        }
    }

    /// X86MSX 가상 디스크 카트리지(`Mapper::Vhd`)가 꽂혀 있는가 (9.0.23 `vhd_on`)
    pub fn vhd_on(&self) -> bool {
        self.slots.carts.iter().flatten().any(|c| c.mapper == Mapper::Vhd)
    }

    /// 가상 하드 `i`(0~5)가 실제로 마운트되어 MSX 에 보이는가 (설정에 폴더가 있어도 마운트에 실패하면 거짓)
    pub fn vhd_up(&self, i: usize) -> bool {
        self.media.vhd_vols.as_deref().is_some_and(|v| v.is_up(i))
    }

    /// MSX-DOS2 방식(매퍼 RAM 96 KB 이상 필요)으로 올라올 가상 하드 폴더가 연결돼 있는데 이 기종의 매퍼 RAM 이 모자란가 (9.0.23 `dos2_mapper_hint` 의 조건 —
    /// 하드 이미지 쪽 `hd_has_nextor` 는 셸이 따로 봄). 모자라면 알림을 띄울 일
    pub fn vhd_dos2_mapper_short(&self) -> bool {
        self.vhd_on() && self.sys.mapper.size >> 14 < 6 && self.media.vhd_vols.as_deref().is_some_and(|v| v.dos2_needed())
    }

    /// 가상 하드 `i`(0~5)에 USB 폴더 `root` 를 마운트한다 (9.0.23 `vhd_mount_all` 의 한 칸). 볼륨 묶음과 USB 가 있어야 함. 실패하면 이유 글
    pub fn vhd_mount(&mut self, i: usize, root: &[u8], mb: u32, kind: i32) -> Result<(), &'static str> {
        let (Some(v), Some(u)) = (self.media.vhd_vols.as_deref_mut(), self.ext.mm.usb_host.as_deref_mut()) else { return Err("memory") };
        if i >= crate::vhd::VHD_N {
            return Err("size");
        }
        if let Some(t) = self.ext.mm.mmv.as_deref_mut() {
            t.thumb_cache_clear(); // 하드 카드가 바뀜 — 옛 폴더의 썸네일을 버림
        }
        v.mount(i, u, root, mb, kind)
    }

    /// 마운트 실패("full")에서 폴더가 필요로 하는 MB
    pub fn vhd_need_mb(&self, i: usize) -> u32 {
        self.media.vhd_vols.as_deref().map_or(0, |v| v.need_mb(i))
    }

    /// 마운트를 시도한 가상 하드 `i` 의 형식 (VF_*)
    pub fn vhd_vol_kind(&self, i: usize) -> i32 {
        self.media.vhd_vols.as_deref().map_or(0, |v| v.vol_kind(i))
    }

    /// 가상 하드의 바뀐 것을 USB 에 반영한다 (USB 가 쓰기를 못 하면 아무것도 안 함). `budget_ms` 0 = 끝까지. 오류 난 볼륨 수
    pub fn vhd_sync(&mut self, budget_ms: u32) -> u32 {
        let (Some(v), Some(u)) = (self.media.vhd_vols.as_deref_mut(), self.ext.mm.usb_host.as_deref_mut()) else { return 0 };
        v.sync_all(u, budget_ms)
    }

    /// [`Msx::vhd_sync`] 의 기다리지 않는 판 (메인 고리의 되쓰기): 파일 쓰기·읽기는 IO 코어에 맡기고 답이 아직이면 바뀐 채로 두고 돌아온다
    pub fn vhd_sync_nb(&mut self, budget_ms: u32) -> u32 {
        let (Some(v), Some(u)) = (self.media.vhd_vols.as_deref_mut(), self.ext.mm.usb_host.as_deref_mut()) else { return 0 };
        v.sync_all_nb(u, budget_ms)
    }

    /// 앱 기록(진단): 가상 하드에서 MSX 가 열어 읽기 시작한 파일·되쓴 파일 ([`crate::vhdvol::VhdVols::take_log`])
    pub fn app_files(&mut self, cb: impl FnMut(usize, &[u8], u32, bool)) {
        if let Some(v) = self.media.vhd_vols.as_deref_mut() {
            v.take_log(cb);
        }
    }

    /// 가상 하드의 쓴 내용이 USB 에 못 간 채 남아 있는가
    pub fn vhd_dirty(&self) -> bool {
        self.media.vhd_vols.as_deref().is_some_and(|v| v.any_dirty())
    }

    /// 가상 하드에 MSX 가 쓴 섹터 수의 합(되풀이 감김). 안 바뀌면 쓰기를 쉬는 중 — 셸이 "2 초 쉬면 USB 에 되쓰기"에 쓴다 (9.0.23 `vhd_wr_ms`)
    pub fn vhd_write_seq(&self) -> u32 {
        self.media.vhd_vols.as_deref().map_or(0, |v| v.write_seq())
    }

    /// USB 호스트가 달려 있는가 (X86 Multimedia 의 USB 직접 접근·가상 하드 폴더가 씀)
    pub fn has_usb_host(&self) -> bool {
        self.ext.mm.usb_host.is_some()
    }

    /// 연결된 USB 호스트가 쓰기를 받는가 (아니면 가상 하드에 쓴 내용은 USB 에 가지 못함)
    pub fn usb_can_write(&self) -> bool {
        self.ext.mm.usb_host.as_deref().is_some_and(|u| u.can_write())
    }

    /// USB 호스트의 마지막 쓰기 실패 이유 (`mmusb::WERR_*`, 없으면 0)
    pub fn usb_write_error(&self) -> u8 {
        self.ext.mm.usb_host.as_deref().map_or(0, |u| u.write_error())
    }

    /// 가상 하드 되쓰기의 마지막 오류 이유 글 ("" = 없음)
    pub fn vhd_last_err(&self) -> &'static str {
        self.media.vhd_vols.as_deref().map_or("", |v| v.last_err)
    }

    /// 가상 하드 `i` 의 섹터 `lba` 를 호스트 쪽에서 읽는다 (MSX 가 하이퍼콜로 읽는 것과 같은 길 — 시험판의 자체 시험이 "MSX 가 쓴 것"을 흉내 낼 때 씀)
    pub fn vhd_sector_read(&mut self, i: usize, lba: u32, buf: &mut [u8; 512]) -> crate::vhd::HdRes {
        let usb: Option<&mut dyn UsbHost> = self.ext.mm.usb_host.as_deref_mut().map(|u| -> &mut dyn UsbHost { u });
        VolsHost { vols: self.media.vhd_vols.as_deref_mut(), usb }.hd_read(i, lba, buf)
    }

    /// 가상 하드 `i` 의 섹터 `lba` 에 호스트 쪽에서 쓴다 (MSX 가 하이퍼콜로 쓰는 것과 같은 길: 메모리 덮개에 남고 `vhd_sync` 가 USB 폴더로 되씀)
    pub fn vhd_sector_write(&mut self, i: usize, lba: u32, buf: &[u8; 512]) -> crate::vhd::HdRes {
        let usb: Option<&mut dyn UsbHost> = self.ext.mm.usb_host.as_deref_mut().map(|u| -> &mut dyn UsbHost { u });
        VolsHost { vols: self.media.vhd_vols.as_deref_mut(), usb }.hd_write(i, lba, buf)
    }

    /// 가상 하드 `i` 의 구조(FAT16 쪽 시험이 쓰는 값): (FAT 시작, FAT 섹터 수, 루트 폴더 시작, 데이터 시작, 클러스터당 섹터, 종류). 마운트가 안 됐으면 `None`
    pub fn vhd_geometry(&self, i: usize) -> Option<(u32, u32, u32, u32, u32, i32)> {
        let v = self.media.vhd_vols.as_deref()?.vf.get(i)?;
        v.is_mounted().then_some((v.first_fat, v.fatsz, v.first_root, v.first_data, v.spc, v.kind))
    }

    /// 가상 하드를 모두 내린다 (먼저 `vhd_sync`)
    pub fn vhd_unmount_all(&mut self) {
        if let Some(v) = self.media.vhd_vols.as_deref_mut() {
            v.unmount_all();
        }
        if let Some(t) = self.ext.mm.mmv.as_deref_mut() {
            t.thumb_cache_clear();
        }
        self.vhd_ide_attach([None, None]); // IDE (Sunrise) 판으로 받치던 장치도 뗌 (다시 마운트하면 다시 붙임)
    }

    /// 방금 `OUT (3Ah~3Fh)` 한 하이퍼콜을 처리한다 (9.0.23 `vhd_io`). 호스트 읽기가 아직이면 `true` (명령을 미룸)
    fn vhd_service(&mut self, cpu: &mut Z80, mem: &mut MemoryMap<'_>) -> bool {
        let port = self.media.vhd_pending;
        let usb: Option<&mut dyn UsbHost> = self.ext.mm.usb_host.as_deref_mut().map(|u| -> &mut dyn UsbHost { u }); // dyn 수명을 줄여 넘김
        let mut vols = VolsHost { vols: self.media.vhd_vols.as_deref_mut(), usb };
        let host: &mut dyn VhdHost = match self.media.vhd_host.as_deref_mut() {
            Some(h) => h,
            None => &mut vols,
        };
        let mut ctx = VhdCtx { mem, fdc: &mut self.media.fdc, mseg: self.sys.mapper.size >> 14, del_held: self.io.kbd[8] & 0x08 == 0 };
        let done = self.media.vhd.call(port, cpu, &mut ctx, host);
        if done {
            self.media.vhd_pending = 0;
        }
        !done
    }

    /// 페이지 1 에 Sunrise·VHD 카트리지가 보이는가 (9.0.23 `ide_page1`)
    fn ide_page1(&self, mem: &MemoryMap<'_>) -> bool {
        let ps = usize::from((mem.primary >> 2) & 3);
        let ss = if mem.subslotted[ps] { usize::from((mem.subslot[ps] >> 2) & 3) } else { 0 };
        self.slots.carts.iter().flatten().any(|c| matches!(c.mapper, Mapper::Sunrise | Mapper::Vhd) && c.slot == ps && (!mem.subslotted[ps] || c.sub == ss))
    }

    /// H.CHPU 훅(FDA4h)에 들어갈 때 IX·IY 를 기억했다가, Sunrise BIOS(페이지 1)로 돌아오면(스택이 들어갈 때보다 올라갔으면) 되돌린다
    /// (9.0.23 `ide_chput_guard`). 한글 훅은 CHPUT 을 건너뛰고 바로 돌아가기도 한다.
    fn ide_chput_guard(&mut self, cpu: &mut Z80, mem: &MemoryMap<'_>) {
        let (pc, sp) = (cpu.pc, cpu.sp);
        if self.media.chput_n > 0 {
            if (0x4000..0x8000).contains(&pc) && sp > self.media.chput_sp[self.media.chput_n - 1] && self.ide_page1(mem) {
                while self.media.chput_n > 1 && sp > self.media.chput_sp[self.media.chput_n - 2] {
                    self.media.chput_n -= 1;
                }
                self.media.chput_n -= 1;
                cpu.ix = self.media.chput_ix[self.media.chput_n];
                cpu.iy = self.media.chput_iy[self.media.chput_n];
            }
            return;
        }
        if pc != 0xFDA4 || !self.ide_page1(mem) {
            return;
        }
        self.media.chput_sp[0] = sp;
        self.media.chput_ix[0] = cpu.ix;
        self.media.chput_iy[0] = cpu.iy;
        self.media.chput_n = 1;
    }

    /// IDE 레지스터 읽기. 동기 모드에서 가상 하드 볼륨 읽기가 아직이면(BSY) 먼저 다시 해 본다 — 본 코어는 USB 를 기다리지 않는다
    fn ide_reg(&mut self, r: u8) -> u8 {
        if !self.media.ide.async_mode && self.media.ide.pending().is_some() {
            self.with_ide(|ide, io| ide.poll_sync(io));
        }
        self.media.ide.read_reg(r)
    }

    /// IDE 컨트롤러(Sunrise IDE 카트리지)가 꽂혀 있는가
    pub fn has_ide(&self) -> bool {
        self.slots.carts.iter().flatten().any(|c| matches!(c.mapper, Mapper::Sunrise | Mapper::BeerIde | Mapper::Gide | Mapper::Gouda))
    }

    /// IDE 에 `f` 를 적용한다 — 저장소가 안 끼워진 쪽은 "장치 없음" 으로.
    fn with_ide<R>(&mut self, f: impl FnOnce(&mut Ide, &mut [&mut dyn SectorIo; 2]) -> R) -> R {
        let (mut n0, mut n1) = (NoDisk, NoDisk);
        // IDE (Sunrise) 판: 가상 하드 볼륨이 장치를 받침 (9.0.23 `vhd_ide_rd`·`vhd_ide_wr`)
        let vi = self.media.vhd_ide;
        let usb: Option<&mut dyn UsbHost> = self.ext.mm.usb_host.as_deref_mut().map(|u| -> &mut dyn UsbHost { u });
        let sh = match (vi[0].is_some() || vi[1].is_some(), self.media.vhd_vols.as_deref_mut(), usb) {
            (true, Some(vols), Some(usb)) => Some(core::cell::RefCell::new(VhdIde { vols, usb })),
            _ => None,
        };
        let mut v0 = sh.as_ref().zip(vi[0]).map(|(sh, i)| VhdIdeIo { sh, i: usize::from(i) });
        let mut v1 = sh.as_ref().zip(vi[1]).map(|(sh, i)| VhdIdeIo { sh, i: usize::from(i) });
        let [a, b] = &mut self.media.ide_io;
        let r0: &mut dyn SectorIo = match (v0.as_mut(), a.as_deref_mut()) {
            (Some(v), _) => v,
            (None, Some(x)) => x,
            (None, None) => &mut n0,
        };
        let r1: &mut dyn SectorIo = match (v1.as_mut(), b.as_deref_mut()) {
            (Some(v), _) => v,
            (None, Some(x)) => x,
            (None, None) => &mut n1,
        };
        f(&mut self.media.ide, &mut [r0, r1])
    }

    /// IDE (Sunrise) 판: 가상 하드 `map[k]`(0~5)를 IDE 마스터(k=0)·슬레이브(k=1)로 붙인다 (9.0.23 `vhd_dos_ide_attach`). 마운트돼 있지 않은 번호는 장치 없음.
    /// 둘 다 `None` 이면 가상 하드가 받치던 장치만 떼고 원래 길(`ide_io`)로 돌린다
    pub fn vhd_ide_attach(&mut self, map: [Option<u8>; 2]) {
        let old = self.media.vhd_ide;
        let map = map.map(|m| m.filter(|&i| self.vhd_up(usize::from(i))));
        self.media.vhd_ide = map;
        if map[0].is_none() && map[1].is_none() {
            for k in 0..2 {
                if old[k].is_some() {
                    self.media.ide.dev[k].attach(0);
                }
            }
            return;
        }
        self.media.ide.async_mode = false; // 볼륨은 메모리 + 같은 USB 길이라 그 자리에서 답함 (Nextor 판 카트리지와 같음)
        for (k, m) in map.iter().enumerate() {
            let total = m.and_then(|i| self.media.vhd_vols.as_deref().map(|v| v.vf[usize::from(i)].total)).unwrap_or(0);
            self.media.ide.dev[k].attach(total);
        }
    }

    /// 마운트된 가상 하드 `i` 의 섹터 수 (없으면 0)
    pub fn vhd_total(&self, i: usize) -> u32 {
        self.media.vhd_vols.as_deref().and_then(|v| v.vf.get(i)).filter(|v| v.is_mounted()).map_or(0, |v| v.total)
    }

    /// IDE (Sunrise) 판으로 가상 하드가 IDE 장치를 받치고 있는가
    pub fn vhd_ide_on(&self) -> bool {
        self.media.vhd_ide.iter().any(Option::is_some)
    }

    /// SCSI 하드 디스크(IDE 마스터 장치 + `ide_io[0]`) 위에서 MB89352 에 `f` 를 적용한다 — 저장소가 없으면 "장치 없음".
    fn with_spc<R>(&mut self, f: impl FnOnce(&mut Mb89352, &mut IdeMedia<'_>) -> R) -> R {
        let (present, sectors) = (self.media.ide.dev[0].present(), self.media.ide.dev[0].sectors());
        let mut n0 = NoDisk;
        let io: &mut dyn SectorIo = match self.media.ide_io[0].as_deref_mut() {
            Some(x) => x,
            None => &mut n0,
        };
        let mut media = IdeMedia { present, sectors, io, dirty: false };
        let r = f(&mut self.media.spc, &mut media);
        if media.dirty {
            self.media.ide.dev[0].dirty = true;
        }
        r
    }

    /// Gouda SCSI: IDE 마스터 장치 + `ide_io[0]` 위에서 WD33C93 에 `f` 를 적용한다 (`with_spc` 와 같은 방식)
    fn with_scsi<R>(&mut self, f: impl FnOnce(&mut Wd33c93, &mut IdeMedia<'_>) -> R) -> R {
        let (present, sectors) = (self.media.ide.dev[0].present(), self.media.ide.dev[0].sectors());
        let mut n0 = NoDisk;
        let io: &mut dyn SectorIo = match self.media.ide_io[0].as_deref_mut() {
            Some(x) => x,
            None => &mut n0,
        };
        let mut media = IdeMedia { present, sectors, io, dirty: false };
        let r = f(&mut self.media.scsi, &mut media);
        if media.dirty {
            self.media.ide.dev[0].dirty = true;
        }
        r
    }

    /// SPC 창 읽기 (9.0.23 `mr_spc`)
    fn spc_read(&mut self, a: u16) -> u8 {
        self.with_spc(|s, d| s.mem_read(d, a))
    }

    /// SPC 창 쓰기 (9.0.23 `spc_mem_write`)
    fn spc_write(&mut self, a: u16, v: u8) {
        self.with_spc(|s, d| s.mem_write(d, a, v));
    }

    /// Sunrise IDE 창 읽기 (9.0.23 `mr_ide`). 창 밖이면 `None`.
    fn sunrise_read(&mut self, n: usize, a: u16) -> Option<u8> {
        if !(0x7C00..0x7F00).contains(&a) {
            return None;
        }
        if a < 0x7E00 {
            // 데이터: 짝수에서 16비트를 읽고 아래, 홀수는 위
            if a & 1 != 0 {
                return self.slots.carts[n].as_ref().map(|c| c.ide_hi);
            }
            let w = self.with_ide(|ide, io| ide.read_data(io));
            if let Some(c) = self.slots.carts[n].as_mut() {
                c.ide_hi = (w >> 8) as u8;
            }
            return Some(w as u8);
        }
        let r = (a & 0x0F) as u8;
        Some(if r == 0x0E {
            self.ide_reg(7) // 보조 상태
        } else if (1..=7).contains(&r) {
            self.ide_reg(r)
        } else {
            0xFF
        })
    }

    /// Sunrise IDE 창 쓰기 (9.0.23 `cw_sunrise`). 창이면 `true`.
    fn sunrise_write(&mut self, n: usize, a: u16, v: u8) -> bool {
        if (0x7C00..0x7E00).contains(&a) {
            if a & 1 != 0 {
                let hi = self.slots.carts[n].as_ref().map_or(0, |c| c.ide_hi);
                self.with_ide(|ide, io| ide.write_data(u16::from(hi) | (u16::from(v) << 8), io));
            } else if let Some(c) = self.slots.carts[n].as_mut() {
                c.ide_hi = v;
            }
            return true;
        }
        if (0x7E00..0x7F00).contains(&a) {
            let r = (a & 0x0F) as u8;
            if r == 0x0E {
                self.media.ide.write_control(v);
            } else if (1..=7).contains(&r) {
                self.with_ide(|ide, io| ide.write_reg(r, v, io));
            }
            return true;
        }
        false
    }

    /// turbo R DOS 2.3 롬의 현재 뱅크를 4000h~7FFFh 칸에 연결 (9.0.23 `dos2_map`)
    pub(crate) fn dos2_map(&self, mem: &mut MemoryMap<'_>) {
        let (first, nb) = self.sys.dos2;
        if nb == 0 {
            return;
        }
        let k = (u16::from(self.sys.dos2_bank) * 2) % nb;
        mem.slot_rd[self.media.fdc_ps][self.media.fdc_ss][2] = first + k;
        mem.slot_rd[self.media.fdc_ps][self.media.fdc_ss][3] = first + k + 1;
    }

    /// 이 칸(8 KiB, 기본·확장 슬롯)에 FDC 레지스터가 있을 수 있는가 (9.0.23 `mc_fdc`: 블록 3·5 = 7FF0h 근처·BFF0h 근처)
    fn fdc_claim(&self, block: usize, ps: usize, ss: usize) -> bool {
        self.media.fdc_kind != 0 && self.media.fdc_kind != 63 && ps == self.media.fdc_ps && (!self.media.fdc_subslotted || ss == self.media.fdc_ss) && (block == 3 || block == 5)
    }

    /// FDC 레지스터 주소면 레지스터 번호(0~3 FDC, 4.. 제어/상태, 16.. TC8566AF), 아니면 -1 (9.0.23 `fdc_reg`)
    fn fdc_reg(&self, a: u16) -> i32 {
        let o = a & 0x3FFF;
        match self.media.fdc_kind {
            64 | 67 => {
                // 대우·내셔널·SVI-738: 0x3FB8~0x3FBF (비트 3~5 무시: 0x3FC7)
                let m = o & 0x3FC7;
                if (0x3F80..=0x3F87).contains(&m) && (o & 0x38) == 0x38 { if o & 4 != 0 { 4 } else { i32::from(o & 3) } } else { -1 }
            }
            143 => if (0x3FF0..=0x3FF7).contains(&o) { 16 + i32::from(o - 0x3FF0) } else { -1 },
            57 => if (0x3FF8..=0x3FFB).contains(&o) { 16 + 2 + i32::from(o - 0x3FF8) } else { -1 }, // DOR 7FF8h, CCR 9, MSR A, 데이터 B
            65 => {
                // 필립스·소니: 0x3FF8~0x3FFF
                if o >= 0x3FF8 { if o - 0x3FF8 < 4 { i32::from(o - 0x3FF8) } else { 4 + i32::from(o - 0x3FFC) } } else { -1 }
            }
            _ => -1,
        }
    }

    /// FDC 레지스터 읽기 (9.0.23 `fdc_mem_read`). 레지스터가 아니거나 롬 값이 보여야 하면 `None`(롬을 그대로 읽는다).
    fn fdc_mem_read(&mut self, now: Cycles, r: i32) -> Option<u8> {
        let now = now.get(); // FDC 쪽 시각은 아직 맨 u64 (Fdc::now·last_access — 셸이 비교)
        if r >= 16 {
            // TC8566AF
            self.media.fdc.now = now;
            self.media.fdc765.poll(now);
            return match r - 16 {
                4 => Some(self.media.fdc765.msr()),
                5 => Some(self.media.fdc765.read_data(&mut self.media.fdc)),
                _ => None,
            };
        }
        if r < 4 {
            return Some(self.media.fdc.read(r as u8, now));
        }
        self.media.fdc.poll(now);
        let f = &self.media.fdc;
        if self.media.fdc_kind == 64 || self.media.fdc_kind == 67 {
            // 비트 7 = IRQ, 비트 6 = DRQ 가 0 일 때 1
            let mut v = 0x7F;
            if f.irq {
                v |= 0x80;
            }
            if f.drq {
                v &= !0x40;
            }
            return Some(v);
        }
        match r {
            4 => Some(f.side as u8 | 0xFE),
            5 => Some((f.drive & 3) as u8 | if f.motor { 0x80 } else { 0 } | 0x7C),
            7 => {
                let mut v = 0xC0;
                if f.irq {
                    v &= !0x40;
                }
                if f.drq {
                    v &= !0x80;
                }
                Some(v)
            }
            _ => None,
        }
    }

    /// FDC 레지스터 쓰기 (9.0.23 `fdc_mem_write`; turbo R 의 롬 뱅크 레지스터는 아직)
    fn fdc_mem_write(&mut self, now: Cycles, r: i32, v: u8) {
        let now = now.get(); // FDC 쪽 시각은 아직 맨 u64
        if r >= 16 {
            self.media.fdc.now = now;
            self.media.fdc765.poll(now);
            match r - 16 {
                2 => {
                    // DOR: 비트 0~1 드라이브, 비트 4~5 모터
                    self.media.fdc.drive = i32::from(v & 1);
                    self.media.fdc.motor = (v >> (4 + (v & 1))) & 1 != 0;
                    if v & 0x04 == 0 {
                        self.media.fdc765.reset(); // 리셋 (비트 2 = 0)
                    }
                }
                5 => self.media.fdc765.write_data(&mut self.media.fdc, v),
                _ => {}
            }
            return;
        }
        if r < 4 {
            self.media.fdc.write(r as u8, v, now);
            return;
        }
        if self.media.fdc_kind == 64 || self.media.fdc_kind == 67 {
            // 비트 0 = 드라이브 A, 비트 1 = 드라이브 B, 비트 2 측면, 비트 3 모터
            self.media.fdc.drive = match v & 3 {
                1 => 0,
                2 => 1,
                _ => 2,
            };
            self.media.fdc.side = i32::from((v >> 2) & 1);
            self.media.fdc.motor = (v >> 3) & 1 != 0;
            return;
        }
        if r == 4 {
            self.media.fdc.side = i32::from(v & 1);
        } else if r == 5 {
            self.media.fdc.drive = i32::from(v & 1);
            self.media.fdc.motor = (v >> 7) & 1 != 0;
        }
    }

    /// 매퍼 매퍼 카트리지 번호 중 첫 것 (9.0.23 `io_cart`)
    fn cart_of(&self, m: Mapper) -> Option<usize> {
        self.slots.carts.iter().position(|c| c.as_ref().is_some_and(|c| c.mapper == m))
    }

    /// 포트 10h(번호)·11h(값) 쓰기 (9.0.23 `iow_psg2`): AY PSG 를 가진 카트리지마다 저마다 풀이해 자기 칩에 받는다 — Dual MSX PSG 카트리지(꽂혀 있으면)와
    /// PSG 가 든 카트리지(Yamanooto·MFR SCC+, [`Mapper::has_psg`]). 모든 카트리지는 독립된 공간이라(2026-11-28) 둘이 같이 꽂히면 둘 다 같은 쓰기를 받고 따로 소리 낸다
    /// (9.0.23 은 본체 `psg2` 하나를 나눠 씀). `p` 는 10h 또는 11h.
    fn psg2_out(&mut self, now: Cycles, p: u8, v: u8) {
        let carts = self.slots.carts.iter_mut().flatten().filter(|c| c.mapper.has_psg()).map(|c| &mut c.psg);
        let dual = self.ext.dual.on && !self.ext.dual.sw_off;
        for psg in dual.then_some(&mut self.ext.dual.psg).into_iter().chain(carts) {
            if p == 0x10 {
                psg.sel = v & 0x0F;
            } else {
                psg.sync(now);
                psg.write(psg.sel, v);
            }
        }
    }

    /// Yamanooto ECHO (9.0.23 `yam_on` + `y_cfg & 2`): A0h(번호)·A1h(값) 쓰기를 ECHO 가 켜진 Yamanooto 카트리지마다 자기 보조 PSG 에도 준다
    fn yam_echo_out(&mut self, now: Cycles, p: u8, v: u8) {
        for c in self.slots.carts.iter_mut().flatten().filter(|c| c.mapper == Mapper::Yamanooto && c.y_cfg & 2 != 0) {
            if p == 0xA0 {
                c.psg.sel = v & 0x0F;
            } else {
                c.psg.sync(now);
                c.psg.write(c.psg.sel, v);
            }
        }
    }

    /// 카트리지 `n` 에 쓰기 (9.0.23 `cart_write`: 매퍼 쓰기 → SCC 시각 맞춤·DAC → 바뀌면 창 다시)
    fn cart_write(&mut self, c: &mut Ctx<'_, '_>, n: usize, a: u16, v: u8) {
        let Some(cart) = self.slots.carts[n].as_mut() else { return };
        let o = cart.write(c.mem, a, v);
        if let Some(s) = o.scc {
            // SCC 레지스터: 바꾸기 전에 지금 시각까지의 소리를 만들어 둠 (9.0.23 scc_catch_up)
            self.sound.psg.sync(c.now);
            cart.scc.render(self.sound.psg.buf_n);
            // 채널 켜기 레지스터(SCC 8Fh · SCC-I AFh)
            if self.sound.gate.muted(Ch::Scc) && matches!(s, SccWrite::Normal(0x8F, v) | SccWrite::Plus(0xAF, v) if v & 0x1F != 0) {
                self.sound.gate.poke |= 1 << Ch::Scc as u32;
            }
            match s {
                SccWrite::Normal(off, v) => cart.scc.write(off, v),
                SccWrite::Plus(off, v) => cart.scc.write_plus(off, v),
            }
        }
        if let Some(d) = o.dac {
            // 9.0.23 dac_push
            self.sound.pcm.da = d;
            if self.sound.pcm.n < PCM_MAX {
                self.sound.pcm.t[self.sound.pcm.n] = (c.now - self.frame_start).get() as u32;
                self.sound.pcm.v[self.sound.pcm.n] = d;
                self.sound.pcm.n += 1;
            }
        }
        if o.remap {
            cart.map(c.mem);
            c.remap = true;
        }
        if let Some((a, v)) = o.spc {
            self.spc_write(a, v);
        }
    }

    /// 이 슬롯 자리에 꽂힌 카트리지 (9.0.23 `md_cart_here` — 마지막 것이 이김)
    fn cart_in(&self, ps: usize, ss: usize) -> Option<usize> {
        self.slots.carts.iter().rposition(|c| c.as_ref().is_some_and(|c| c.slot == ps && c.sub == ss))
    }

    fn sync_vdp(&self, c: &mut Ctx<'_, '_>) {
        // 9.0.23 sync_int 의 VDP 부분 (이 기계에는 다른 인터럽트 장치가 없음, SFG 없음 → 벡터 FFh)
        c.irq.set(IrqLine::Vdp, self.video.vdp.irq());
        *c.int_vec = 0xFF;
    }

    /// 프레임 줄 수 (9.0.23 `msx_frame_lines`: V99x8 은 R#9 NT. TMS9929A(PAL) 기종은 아직 없음)
    fn lines_total(&self) -> u32 {
        if self.video.vdp.pal() { LINES_PAL } else { LINES_NTSC }
    }

    /// 진행 중인 줄 단위 VDP 명령을 지금 시각만큼 실행 (9.0.23 `vdp_sync`)
    fn vdp_sync(&mut self, now: Cycles) {
        let v = &mut self.video.vdp;
        if !v.job_active {
            return;
        }
        let now = now.get(); // VDP 줄 단위 명령 시각(job_t0·job_t1)은 msx-video 안 맨 u64
        if v.job_t1 == 0 || now >= v.job_t1 {
            let t = v.job_tny;
            v.job_run(t);
        } else if now > v.job_t0 {
            let upto = (u64::from(v.job_tny as u32) * (now - v.job_t0) / (v.job_t1 - v.job_t0)) as i32;
            v.job_run(upto);
        }
    }

    /// 새 명령이 줄 단위면 진행 시간을 정함 (9.0.23 `vdp_job_arm`, 명령 시간 흉내 켬)
    fn vdp_job_arm(&mut self, now: Cycles) {
        let v = &mut self.video.vdp;
        if !v.job_active {
            return;
        }
        if v.job_t1 == 0 && self.video.vdp_busy_until > now {
            v.job_t0 = now.get();
            v.job_t1 = self.video.vdp_busy_until.get();
        } else if self.video.vdp_busy_until <= now {
            let t = v.job_tny;
            v.job_run(t);
        }
    }

    /// VDP 명령이 끝나는 시각 (9.0.23 `vdp_cmd_end`: 화면 안·밖 줄마다 속도를 바꿔 가며 일의 양을 소진)
    fn vdp_cmd_end(&self, now: Cycles) -> Cycles {
        let con = (self.video.vdp.cmd_cost / 6).max(1);
        let coff = (self.video.vdp.cmd_cost_off / 6).max(1).min(con);
        let total = self.lines_total();
        let lines = self.video.vdp.lines;
        let mut line = self.video.cur_line;
        let mut t = now;
        let mut w: u64 = 1 << 30; // 남은 일 (1.0 = 2^30)
        let mut avail = (i64::from(TPL) - (t - self.video.line_start).get() as i64).max(1);
        for _ in 0..1200 {
            let on = line < lines || line == total - 1;
            let c = u64::from(if on { con } else { coff });
            let need = (w * c) >> 30;
            if need <= avail as u64 {
                return t + Cycles::new(need);
            }
            w -= ((avail as u64) << 30) / c;
            t += Cycles::new(avail as u64);
            line += 1;
            if line >= total {
                line = 0;
            }
            avail = i64::from(TPL);
        }
        t + Cycles::new((w * u64::from(con)) >> 30)
    }

    /// Geo3D 가 만든 VDP 명령을 레지스터에 씀 (9.0.23 `g3_issue`) — 쓰는 순서는 RTL 과 같게: LRMM = R#32..R#45, R#47..R#50, 마지막에 R#46(= 시작), LINE = R#36..R#46
    fn g3_issue(&mut self, c: &mut Ctx<'_, '_>, cmd: &crate::geo3d::Cmd) {
        self.video.vdp.line_t = self.vdp_line_t(c);
        if cmd.n == 19 {
            for (k, &b) in cmd.b[..14].iter().enumerate() {
                self.video.vdp.set_reg(32 + k, b);
            }
            for (k, &b) in cmd.b[14..18].iter().enumerate() {
                self.video.vdp.set_reg(47 + k, b);
            }
            self.video.vdp.set_reg(46, cmd.b[18]);
        } else {
            for (k, &b) in cmd.b[..11].iter().enumerate() {
                self.video.vdp.set_reg(36 + k, b);
            }
        }
        self.vdp_after_ctrl(c); // 인터럽트 갱신, 명령 시간, 줄 단위 명령 시작
    }

    /// Geo3D 사건 (9.0.23 `g3_event`): VDP 가 놀 때(CE=0) 명령을 하나씩 넣는다
    fn g3_event(&mut self, c: &mut Ctx<'_, '_>) {
        if !self.video.vdp.v9968 || !self.ext.geo3d.as_deref().is_some_and(Geo3d::busy) {
            return;
        }
        let now = c.now;
        if now < self.video.vdp_busy_until {
            c.sched.set(Event::Geo3d, self.video.vdp_busy_until); // VDP 가 아직 명령 중 (CE=1)
            return;
        }
        self.vdp_sync(now);
        let Some(cmd) = self.ext.geo3d.as_deref_mut().and_then(Geo3d::next_cmd) else { return };
        self.g3_issue(c, &cmd);
        if self.ext.geo3d.as_deref().is_some_and(Geo3d::busy) {
            c.sched.set(Event::Geo3d, if self.video.vdp_busy_until > now { self.video.vdp_busy_until } else { now + Cycles::new(1) });
        }
    }

    /// 9.0.23 `r800_vdp_wait`: R800 은 VDP 접근 사이 Z80 시간 31 을 기다림
    fn r800_vdp_wait(&mut self, c: &mut Ctx<'_, '_>) {
        c.wait_until(self.video.vdp_io_last + Cycles::new(31));
        self.video.vdp_io_last = c.now;
    }

    /// VDP 레지스터를 쓴 뒤 (9.0.23 iow_vdp 99h·9Bh 꼬리): 인터럽트, 명령 시간, 줄 단위 명령 시작
    fn vdp_after_ctrl(&mut self, c: &mut Ctx<'_, '_>) {
        self.sync_vdp(c);
        if core::mem::take(&mut self.video.vdp.cmd_issued) {
            // 새 명령이나 STOP 이면 앞 명령의 CE 시간은 끝 (V9938 은 STOP 에서 바로 CE=0)
            self.video.vdp_busy_until = c.now;
        }
        if self.video.vdp.cmd_cost != 0 {
            self.video.vdp_busy_until = self.vdp_cmd_end(c.now);
            self.video.vdp.cmd_cost = 0;
        }
        self.vdp_job_arm(c.now);
    }

    fn vdp_line_t(&self, c: &Ctx<'_, '_>) -> i32 {
        (c.now - self.video.line_start).get() as i32 * if c.r800 { 3 } else { 1 } + VDP_IO_DELAY
    }

    /// 마우스 포트의 8번 핀(R#15 비트 4+포트)이 바뀌면 다음 4비트로 넘어간다 (9.0.23 `iow_psg`).
    fn mouse_pin_changed(&mut self, now: Cycles, v: u8) {
        let pin = (v >> (4 + self.io.mouse_port as u32)) & 1;
        if pin == self.io.mouse_pin {
            return;
        }
        if now.wrapping_sub(self.io.mouse_t) >Cycles::new(MSX_CLOCK_HZ * 3 / 1000) {
            self.io.mouse_phase = 3; // 3 ms 넘게 쉬면 처음부터
        }
        self.io.mouse_t = now;
        self.io.mouse_phase = (self.io.mouse_phase + 1) & 3;
        if self.io.mouse_phase == 0 {
            // 새로 읽기 시작: 쌓인 값을 넘김 (-128~127)
            let x = self.io.mouse_cx.clamp(-128, 127);
            let y = self.io.mouse_cy.clamp(-128, 127);
            self.io.mouse_lx = x;
            self.io.mouse_ly = y;
            self.io.mouse_cx -= x;
            self.io.mouse_cy -= y;
        }
        self.io.mouse_pin = pin;
    }

    /// PC 쪽 마우스 입력을 쌓는다: `dx`·`dy` = PC 방향(오른쪽·아래가 +), `buttons` = 비트 0 왼쪽 · 1 오른쪽.
    /// MSX 는 왼쪽·위가 + 라 부호를 뒤집어 쌓는다(9.0.23 `fe.c`). 마우스 포트가 꺼져 있으면(-1) 버린다.
    pub fn mouse_input(&mut self, dx: i32, dy: i32, buttons: u8) {
        if self.io.mouse_port < 0 {
            return;
        }
        self.io.mouse_cx -= dx;
        self.io.mouse_cy -= dy;
        self.io.mouse_btn = buttons & 3;
    }

    fn psg_read(&self, now: Cycles) -> u8 {
        match self.sound.psg.sel {
            14 => {
                // 조이스틱 (포트 = R15 비트 6), 0 = 눌림.
                let port = usize::from((self.sound.psg.reg[15] >> 6) & 1);
                // 마우스 포트라도 마우스 프로그램이 8번 핀을 건드린 지 1초가 안 됐을 때만 마우스로 보인다. 그렇지 않으면 그냥 조이스틱
                // (갤러그·갤럭시안 같은 게임이 포트 1 조이스틱을 직접 읽음) — 9.0.23 4.0.2
                if i32::from(self.io.mouse_port) == port as i32 && now.wrapping_sub(self.io.mouse_t) < Cycles::from_secs(1) {
                    let v = match self.io.mouse_phase {
                        0 => self.io.mouse_lx >> 4,
                        1 => self.io.mouse_lx,
                        2 => self.io.mouse_ly >> 4,
                        _ => self.io.mouse_ly,
                    };
                    return 0xC0 | ((!self.io.mouse_btn & 3) << 4) | (v & 0x0F) as u8;
                }
                0xC0 | (!self.io.joy[port] & 0x3F)
            }
            s => self.sound.psg.reg[usize::from(s & 0x0F)],
        }
    }

    /// 9.0.23 `set_ppi_c`: 키 클릭 비트가 바뀌면 그 시점까지 소리를 만든 뒤 반영
    fn set_ppi_c(&mut self, now: Cycles, v: u8) {
        if (v ^ self.io.ppi_c) & 0x80 != 0 {
            self.sound.psg.sync(now);
            self.sound.psg.click = v & 0x80 != 0;
        }
        self.io.ppi_c = v;
    }

    /// 9.0.23 `msx_run_frame` 끝의 섞기 (PSG ×1.196 + 카트리지 DAC + 두 번째 PSG ×1.14 + SCC 카트리지들, 이 기계에 있는 음원만). 합(audio)과 좌우(out_l/out_r).
    fn mix(&mut self, now: Cycles) {
        self.lines_frame(); // 세부 믹서에 남긴 값 (새로 꽂은 카트리지·새로 만든 칩에도)
        self.mix_sel(now, None);
    }

    /// MSX 가 멈춰 있는 동안(일시 정지 등)의 한 프레임: **MIDI 만** `n` 표본 만들어 믹서를 거쳐 내보낸다 (`sound.out_*`·`wide_*`·`audio_n`).
    /// MIDI 기기는 MSX 와 따로 도는 기계라 MSX 가 멈춰도 울리던 음이 제 박자로 이어진다 (마스터님 2026-12-12 "MIDI·믹서는 MSX 와 관계없는 기계").
    /// MSX 음원(PSG·FM·SCC …)과 CPU 는 건드리지 않는다. 섞는 길은 MSX 프레임과 같은 코드(MIDI 맡김·쿠션·기계별 음량·MIDI 채널 음량)라 소리 셈이 같다
    pub fn midi_only_frame(&mut self, n: usize) {
        let now = self.frame_start;
        self.mix_sel(now, Some(n));
    }

    /// MSX 가 바깥 장치(가상 하드의 USB 읽기)를 기다리느라 이번 프레임 소리 표본이 `want` 보다 모자라면, 모자란 만큼 **MIDI 만** 더 만들어 뒤에 잇는다 (2026-12-16).
    /// MSX 시계가 선 동안 MSX 음원은 함께 서지만, MIDI 기기는 MSX 와 따로 도는 기계라 울리던 음이 이어진다 — 사운드카드가 비어 "툭" 끊기지 않는다
    /// (실기 LOG: X86FC2 를 읽는 4 프레임 동안 표본 0 개 → 모자람 5 번). MIDI 기계가 없거나 모자라지 않으면 아무것도 안 한다.
    /// 먼저 이번 프레임을 섞어 둔 뒤(`sound.mix_down`) 부른다. 결과: `sound` 의 `out_*`·`wide_*`·`audio` 가 `want` 표본, `audio_n == want`
    pub fn midi_top_up(&mut self, want: usize) {
        let n0 = self.sound.audio_n;
        let want = want.min(FRAME_MAX);
        if n0 >= want || !self.ext.synth.midibus.as_deref().is_some_and(|b| b.n > 0) {
            return;
        }
        let k = want - n0;
        // 앞 몫(MSX 가 만든 n0)을 뒤 [k..want] 로 비켜 두고, MIDI 몫 k 를 [0..k] 에 섞은 뒤 왼쪽으로 k 돌려 "앞 몫 + MIDI 몫" 차례로
        let s = &mut self.sound;
        s.wide_l.0.copy_within(0..n0, k);
        s.wide_r.0.copy_within(0..n0, k);
        s.out_l.copy_within(0..n0, k);
        s.out_r.copy_within(0..n0, k);
        s.audio.copy_within(0..n0, k);
        self.midi_only_frame(k);
        let s = &mut self.sound;
        if s.ext_mix {
            s.mix_down();
        }
        s.wide_l.0[..want].rotate_left(k);
        s.wide_r.0[..want].rotate_left(k);
        s.out_l[..want].rotate_left(k);
        s.out_r[..want].rotate_left(k);
        s.audio[..want].rotate_left(k);
        s.audio_n = want;
    }

    /// MIDI 믹서에서 방금 끈 채널의 울리던 음을 끈다: 꺼진 채널은 그 뒤의 "음 끄기"도 안 받으므로, 여기서 보내지 않으면 끝없이 울린다
    fn midi_rx_closed(&mut self) {
        let n = self.ext.synth.midibus.as_deref().map_or(0, |b| b.n);
        for i in 0..n {
            let off = self.ext.synth.midibus.as_deref_mut().map_or(0, |b| b.closed(i));
            for ch in (0..16u8).filter(|c| off >> c & 1 != 0) {
                let s = 0xB0 | ch;
                // 페달 놓기 · 소리 끄기 · 음 모두 끄기
                self.midi_dev_feed(i, &[(s, 0), (64, 0), (0, 0), (s, 0), (0x78, 0), (0, 0), (s, 0), (0x7B, 0), (0, 0)]);
            }
        }
    }

    /// 섞기 본체. `only` = MIDI 만 (그 표본 수) — MSX 음원 섞기(`rest`)는 건너뛴다
    fn mix_sel(&mut self, now: Cycles, only: Option<usize>) {
        self.midi_rx_closed();
        let n = only.unwrap_or(self.sound.psg.buf_n).min(FRAME_MAX);
        // 채널 입력판 두 장 — MSX 음원들은 `msx_in`, MIDI 기기들은 `midi_in`. 끝에서 믹서(`mixer::mix_down`)가 둘을 받아 더하고 자른다
        // (믹서는 MSX 와 따로 있는 기계, 마스터님 2026-12-12). 판마다 채널 좌우 이득(팬)과 채널별 최대 진폭을 가진다
        let mut msx_in = crate::mixer::ChanIn::<{ Ch::N }>::new(&self.sound.pan, n);
        let mut midi_in = crate::mixer::ChanIn::<{ Ch::N }>::new(&self.sound.pan, n);
        // 모노 음원 (9.0.23 ADDC) / 자체 좌우가 있는 음원 (9.0.23 ADDC_STEREO) — MSX 판에 담음
        macro_rules! add_mono {
            ($i:expr, $v:expr, $ch:expr) => {
                msx_in.mono($i, $v, $ch as usize)
            };
        }
        macro_rules! add_stereo {
            ($i:expr, $mono:expr, $lv:expr, $rv:expr, $ch:expr) => {
                msx_in.stereo($i, $mono, $lv, $rv, $ch as usize)
            };
        }
        // MIDI 합성(가장 무거움 — SC-55 는 한 코어의 약 14 %)은 일꾼 코어에 맡겨 아래 다른 음원 섞기와 겹쳐 한다 (구조조정 P6).
        // 합성기(`ext.synth`)를 잠시 꺼내 일꾼에게 빌려 주므로 나머지 섞기와 만지는 값이 겹치지 않고, 결과는 혼자 할 때와 같다
        // (정수 더하기라 섞는 차례도 상관없음). 일꾼이 없거나 합성이 가벼우면 혼자 차례로 한다.
        let mut mo = MidiOut::new();
        let (idle0, shed0) = (self.ext.synth.midi_idle_frames, self.ext.synth.shed);
        // MSX 보호: 무거운 롬 음원은 일꾼에 맡겨 두고 기다리지 않는다 ([`MidiPipe`]) — 맡김 길이 이 프레임 MIDI 를 처리했으면 옛 합성 길은 건너뛴다
        let piped = match self.ext.fork.0 {
            Some(f) => self.ext.synth.pipe_step(f, n, &mut mo),
            None => false,
        };
        let mut synth = core::mem::replace(&mut self.ext.synth, MidiSynth::placeholder());
        if !piped {
            synth.btn_apply(); // 전면창 단추 판 (프레임 경계, 일꾼에 빌려 주기 전이라 겹침 없음)
        }
        // 롬 음원 두 대(GS 계열 + MT-32)가 꽂혀 있고 어느 한쪽이라도 무거우며 코어가 셋 이상이면(칸 0·칸 2 에 일꾼 둘) 둘을 서로 다른 일꾼에 나눈다 (`render_frame_split`).
        // 코어가 둘뿐이거나 칸을 못 쥐면 예전처럼 일꾼 하나가 차례로 하고, 일꾼이 없으면 이 코어가 차례로 한다 — 어느 길이든 결과는 같다.
        let (heavy_gs, heavy_mt) = if piped { (false, false) } else { synth.heavy() };
        let fork = if heavy_gs || heavy_mt { self.ext.fork.0 } else { None };
        let split = match fork {
            // 한 대만 무거워도 두 대가 꽂혀 있으면 나눠 둔다 (맡김 길과 같은 규칙, 마스터님 결정 2026-12-11)
            Some(f) if f.lanes() >= 3 && f.has_slot(0) && f.has_slot(2) => synth.split_devs(),
            _ => None,
        };
        {
            let mut rest = || {
            if only.is_some() {
                return; // MIDI 만 도는 프레임: MSX 음원은 멈춰 있다
            }
            for (i, &p) in self.sound.psg.buf[..n].iter().enumerate() {
                add_mono!(i, i32::from(p) * 1196 / 1000, Ch::Psg);
            }
            // I-O 동작음: 상태를 보고 밀린 몫을 쌓은 뒤, 소리를 내보내는 프레임에만 흘려 낸다
            {
                let f = &self.media.fdc;
                let t = crate::iosnd::IoNow {
                    motor: f.motor && f.drv.iter().any(|d| d.data.is_some()),
                    head: [f.drv[0].head, f.drv[1].head],
                    disk_in: [f.drv[0].data.is_some(), f.drv[1].data.is_some()],
                    fd_acc: self.media.vhd.fd_acc.0,
                    hd_acc: self.media.ide.accesses().wrapping_add(self.media.vhd.hd_acc.0),
                    tape_motor: self.io.tape.motor(),
                    tape_pos: self.io.tape.pos(),
                    carts: self.slots.carts.iter().flatten().count() as u8,
                    resets: self.sound.io_resets.0,
                    prn_chars: self.io.printer.chars.0,
                    prn_lines: self.io.printer.lines.0,
                    prn_returns: self.io.printer.returns.0,
                };
                let snd = &mut self.sound;
                snd.io.observe(t);
                let vol = i32::from(snd.vol_io);
                if vol == 0 {
                    snd.io.hush();
                } else if !snd.io_hold && snd.io.busy() {
                    for i in 0..n {
                        add_mono!(i, snd.io.sample(i) * vol / 100, Ch::Io);
                    }
                }
            }
            if !self.sound.psg.tone_seen {
                msx_in.lv[Ch::Psg as usize] = 0; // 키 클릭만이면 PSG 계기 꺼짐 (9.0.23 3.7.2)
            }
            self.sound.psg.tone_seen = false;
            // 카트리지 DAC (turbo R PCM 과 같은 줄): 프레임 안 DA 값을 시간대로
            if (self.io.tr.pcm || self.cart_of(Mapper::FrScc).is_some()) && self.sound.vol_pcm > 0 && n > 0 {
                let frame_t = (now - self.frame_start).get() as u32;
                let p = &self.sound.pcm;
                let init = if p.n > 0 { p.last } else { p.da };
                // 대역 제한: DA 값이 바뀐 시각마다 계단을 창 사인으로 둥글게 해 표본에 더함 (한 점만 집으면 DA 를 쓰는 시각이 표본 칸에 걸려 지직거림. 8 표본 늦게 나옴)
                let mut band = [0i32; FRAME_MAX];
                self.sound.dac.run(init, &p.t[..p.n], &p.v[..p.n], frame_t, &mut band[..n]);
                for (i, &lv) in band[..n].iter().enumerate() {
                    let v = self.sound.pcm_lines.gain(0, lv * 55 * i32::from(self.sound.vol_pcm) / 100 / 256);
                    if self.sound.pcm_lines.watching() {
                        self.sound.pcm_lines.tap(0, v * 2);
                    }
                    add_mono!(i, v, Ch::Pcm);
                }
            }
            self.sound.pcm.last = self.sound.pcm.da;
            // 두 번째 AY PSG 들 — 카트리지마다 자기 칩을 돌려 자기 채널로 (카트리지 하나 = 채널 하나, 모든 카트리지는 독립된 공간, 2026-11-28 마스터님 결정):
            // Dual MSX PSG → DUALPSG, Yamanooto → YAMANOOTO, MFR SCC+ → MFRSCC (그 카트리지의 SCC 와 같은 채널). 크기는 모두 ×1.14 (9.0.23 `psg2` 와 같음).
            // 9.0.23 은 칩 `psg2` 하나를 나눠 쓰고 Yamanooto·MFR SCC+ 의 소리를 PSG2 채널로 뺐음 — 이 부분은 9.0.23 과 다름
            let (v_dual, v_yam, v_mfr) = (self.sound.vol_dual, self.sound.vol_yam, self.sound.vol_mfr);
            // 보조 PSG 만 끔 (소리 탭 "AY PSG2")
            let (a_yam, a_mfr) = if self.sound.gate.psg2_off { (0, 0) } else { (v_yam, v_mfr) };
            let dual = self.ext.dual.on && !self.ext.dual.sw_off;
            let carts = self.slots.carts.iter_mut().flatten().filter(|c| c.mapper.has_psg()).map(|c| {
                let (ch, vol) = if c.mapper == Mapper::Yamanooto { (Ch::Yamanooto, a_yam) } else { (Ch::Mfr, a_mfr) };
                (&mut c.psg, ch, vol)
            });
            for (psg, ch2, vol) in dual.then_some((&mut self.ext.dual.psg, Ch::Dual, v_dual)).into_iter().chain(carts) {
                psg.sync(now);
                psg.vol_tone = vol; // 음량은 다음 프레임 표본부터 (9.0.23 도 믹서 → 칩)
                psg.vol_click = 0;
                let nn = psg.buf_n.min(n);
                for (i, &p) in psg.buf[..nn].iter().enumerate() {
                    add_mono!(i, i32::from(p) * 1140 / 1000, ch2);
                }
            }
            // Joyrex PSG (SN76489): 믹서 Joyrex 채널 (RMS 3060 → 3950)
            if self.joyrex_on() {
                let sn = &mut self.ext.joyrex.sn;
                sn.sync(now);
                sn.vol = self.sound.vol_joyrex;
                let nn = sn.buf_n.min(n);
                for (i, &p) in sn.buf[..nn].iter().enumerate() {
                    add_mono!(i, i32::from(p) * 1290 / 1000, Ch::Joyrex);
                }
            }
            // SCC 카트리지마다: Yamanooto·MFR SCC+ 는 자기 채널(카트리지 하나 = 채널 하나, 2026-11-28), 그 밖은 SCC 채널
            let (v_scc, v_yam, v_mfr) = (i32::from(self.sound.vol_scc), i32::from(self.sound.vol_yam), i32::from(self.sound.vol_mfr));
            let scc_off = self.sound.gate.muted(Ch::Scc);
            for c in self.slots.carts.iter_mut().flatten().filter(|c| c.mapper.has_scc()) {
                let (ch, vol) = match c.mapper {
                    Mapper::Yamanooto => (Ch::Yamanooto, if scc_off { 0 } else { v_yam }),
                    Mapper::MfrSccP => (Ch::Mfr, if scc_off { 0 } else { v_mfr }),
                    _ => (Ch::Scc, v_scc),
                };
                let mut tmp = [0i16; FRAME_MAX];
                if c.scc.st {
                    // Yamanooto: 채널별 좌우(가운데·L67·R67·L67·R67) — 합·계기는 모노 합, 좌우는 따로 만든 값에 믹서 채널 이득 (9.0.23 `scc_mix_st`)
                    let (mut tl, mut tr) = ([0i16; FRAME_MAX], [0i16; FRAME_MAX]);
                    c.scc.mix_st(&mut tmp, &mut tl, &mut tr, n, vol);
                    for i in 0..n {
                        add_stereo!(i, i32::from(tmp[i]), i32::from(tl[i]), i32::from(tr[i]), ch);
                    }
                } else {
                    c.scc.mix(&mut tmp, n, vol);
                    for (i, &t) in tmp[..n].iter().enumerate() {
                        add_mono!(i, i32::from(t), ch);
                    }
                }
            }
            // Y8960: 카트리지 안에서 좌우·그룹·마스터 음량까지 섞은 것에 믹서 채널 음량만
            if self.y8960_on() {
                let v = i32::from(self.sound.vol_y8960);
                // 내장판의 OPLL-EX = 이 기종의 MSX-MUSIC: 그 칸의 끄기·음량·좌우를 따름
                let mus = if self.ext.music.force == 1 { 0 } else { i32::from(self.sound.vol_mm) };
                if let Some(y) = self.ext.y8960.as_mut() {
                    let k = y.frame_end();
                    if y.core.builtin && mus > 0 && k > 0 {
                        for i in 0..n {
                            let at = i.min(k - 1);
                            let (l, r) = (y.core.mus_l[at] * mus / 100, y.core.mus_r[at] * mus / 100);
                            add_stereo!(i, (l + r) / 2, l, r, Ch::Mm);
                        }
                    }
                    if v > 0 && k > 0 {
                        for i in 0..n {
                            let at = i.min(k - 1);
                            let (l, r) = (y.core.out_l[at] * v / 100, y.core.out_r[at] * v / 100);
                            add_stereo!(i, (l + r) / 2, l, r, Ch::Y8960);
                        }
                    }
                }
            }
            // SFG(YM64): 55,930 Hz → 48 kHz 선형 보간, 좌우는 RL 비트 (합은 좌우 평균)
            // SFG 카트리지마다 자기 칩을 돌려 OPP 채널에 더함 (2026-11-28 카트리지마다 독립 — 하나면 9.0.23 과 같음)
            let vs = i32::from(self.sound.vol_sfg);
            for s in self.slots.carts.iter_mut().flatten().filter(|c| c.mapper == Mapper::Sfg).map(|c| &mut c.sfg) {
                for i in 0..n {
                    s.opm_acc += 3_579_545 / 64;
                    while s.opm_acc >= 48_000 {
                        s.opm_acc -= 48_000;
                        s.opm_pl = s.opm_l;
                        s.opm_pr = s.opm_r;
                        let (l, r) = s.opm.calc();
                        s.opm_l = l;
                        s.opm_r = r;
                    }
                    if vs == 0 {
                        continue;
                    }
                    let f = (s.opm_acc >> 5) as i32;
                    let il = s.opm_pl + (s.opm_l - s.opm_pl) * f / 1500;
                    let ir = s.opm_pr + (s.opm_r - s.opm_pr) * f / 1500;
                    let (l, r) = (il * vs * 68 / 10000, ir * vs * 68 / 10000);
                    add_stereo!(i, (l + r) / 2, l, r, Ch::Sfg);
                }
            }
            // MoonSound: 프레임 끝까지 만들고 섞음 (합 + 좌우)
            if self.ms_on() {
                self.ms_sync(now);
                while self.ext.moon.ms_pos < n && self.ext.moon.ms_pos < self.ext.moon.ms_buf.len() {
                    self.ms_make_sample();
                }
                if self.sound.vol_ms > 0 && self.ext.moon.ms_pos > 0 && n > 0 {
                    let vm = i32::from(self.sound.vol_ms);
                    for i in 0..n {
                        let at = i * self.ext.moon.ms_pos / n;
                        add_stereo!(
                            i,
                            i32::from(self.ext.moon.ms_buf[at]) * vm / 100,
                            i32::from(self.ext.moon.ms_buf_l[at]) * vm / 100,
                            i32::from(self.ext.moon.ms_buf_r[at]) * vm / 100,
                            Ch::Ms
                        );
                    }
                }
                self.ext.moon.ms_pos = 0;
            }
            // Makoto (YM2608 칩 하나 = 채널 하나): FM·ADPCM 은 좌우 (합은 ×11/16, 좌우는 각각 ×11/8), 칩 안 SSG 는 한 소리 ×11/15.
            // 둘 다 MAKOTO 채널의 음량·좌우를 따름 (9.0.23 은 SSG 를 MAKSSG 채널로 따로 뺐음 — 마스터님 결정 2026-11-28 으로 합침). 프레임 끝까지 만들고 섞음
            if self.makoto_on() && n > 0 {
                let el = (now - self.frame_start).get();
                let cnt = self.ext.makoto.frame_end(el, n);
                let vf = i32::from(self.sound.vol_mk);
                if vf > 0 {
                    let b = &self.ext.makoto.buf;
                    for i in 0..cnt {
                        let (bl, br) = (i32::from(b[0][i]), i32::from(b[1][i]));
                        add_stereo!(i, (bl + br) * 11 / 16 * vf / 100, bl * 11 / 8 * vf / 100, br * 11 / 8 * vf / 100, Ch::Mk);
                        add_mono!(i, i32::from(b[2][i]) * 11 / 15 * vf / 100, Ch::Mk);
                    }
                }
                // 다음 프레임은 남은(음수 또는 작은 양수) 클록에서 이어 감
                self.ext.makoto.frame_done(el);
            }
            // FM Towns 음원 (MSX 포트): 프레임 끝까지 만들고 섞음 (믹서 FM Towns 음량, 합 + 좌우)
            if self.ext.fmd.is_some() && n > 0 {
                let vf = i32::from(self.sound.vol_fmt);
                if let Some(d) = self.ext.fmd.as_deref_mut() {
                    d.sync(now - self.frame_start);
                    d.fill_to(n);
                    if vf > 0 {
                        for i in 0..n.min(d.pos) {
                            let (bl, br) = (i32::from(d.buf_l[i]), i32::from(d.buf_r[i]));
                            add_stereo!(i, (bl + br) / 2 * vf / 100, bl * vf / 100, br * vf / 100, Ch::Fmt);
                        }
                    }
                    d.pos = 0;
                }
            }
            // X86 Multimedia 소리 (9.0.23 8.0.97 MMX 채널): 해독해 둔 48 kHz 를 가져옴 (최대치 ≈ PCM DAC 최대치 128×55). **믹서 음량 0 이어도** 소리 시계(위치)는 흘러야 하므로 항상 가져감
            if n > 0 && self.mmedia_on() {
                let vm = i32::from(self.sound.vol_mmx);
                let (mut mv, mut ml, mut mr) = ([0i16; FRAME_MAX], [0i16; FRAME_MAX], [0i16; FRAME_MAX]);
                let n = n.min(FRAME_MAX);
                if let Some(d) = self.ext.mm.mvs.as_deref_mut() {
                    // USB 가 있으면 파일 길을 끼워 USB MP3 재생(0Ch)을 돌림 — 소리를 가져가고(`render`) 이어서 파일에서 조금 더 채움(9.0.23 `mvsnd_tick`)
                    let on = match (self.ext.mm.mmu.as_deref(), self.ext.mm.usb_host.as_deref_mut()) {
                        (Some(u), Some(h)) => {
                            let mut file = UsbFile { mmu: u, host: h };
                            let on = d.render_stereo_f(&mut mv[..n], &mut ml[..n], &mut mr[..n], Some(&mut file as &mut dyn MvFile));
                            d.tick(Some(&mut file as &mut dyn MvFile));
                            on
                        }
                        _ => d.render_stereo(&mut mv[..n], &mut ml[..n], &mut mr[..n]),
                    };
                    // 9.0.23 mmvid_tick: 프레임 끝에 소리 먹이기·영상 갱신
                    if let (Some(vid), Some(u)) = (self.ext.mm.mmv.as_deref_mut(), self.ext.mm.mmu.as_deref_mut()) {
                        vid.note_vhd_write(self.media.vhd_vols.as_deref().map_or(0, |v| v.write_seq())); // MSX 가 가상 하드에 쓰면 썸네일 캐시를 비움
                        let text = self.ext.mm.text_font.map(|s| (s, self.ext.mm.text_font_big));
                        // 영상 화면 변환(줄이기·YUV→RGB)은 일꾼 코어와 줄 띠로 나눠 한다 (일꾼이 없거나 칸이 바쁘면 혼자 — 결과는 같음)
                        let fork = self.ext.fork.0;
                        let duo = fork.map(ForkDuo);
                        let par = duo.as_ref().map(|d| d as &dyn crate::mp4conv::Duo);
                        // MSX 디스크 파일 길(`vhd_dfind`): 가상 하드 카트리지가 있으면 호스트를 감싸 `disk_find` 를 더함
                        let vols = if self.slots.carts.iter().flatten().any(|c| c.mapper == Mapper::Vhd) { self.media.vhd_vols.as_deref() } else { None };
                        match self.ext.mm.usb_host.as_deref_mut() {
                            Some(h) => vid.tick(&mut VidDev { usb: u, host: &mut DiskHost { inner: h, vols, vhd: &self.media.vhd, img: &mut self.media.img_vol, fdc: &self.media.fdc, hd: self.media.img_io.as_deref_mut().map(|h| h as &mut dyn SectorIo) }, avail: true, vdp: &mut self.video.vdp, snd: Some(&mut *d), text, mp4: self.ext.mm.mp4e.as_deref_mut().map(|e| e as &mut dyn Mp4Engine), v9: mmv9::out(&mut self.video.v9, &mut self.video.v9w), cart: self.video.cartw.as_deref_mut(), par , fork }),
                            None => vid.tick(&mut VidDev { usb: u, host: &mut NoUsb, avail: false, vdp: &mut self.video.vdp, snd: Some(&mut *d), text, mp4: self.ext.mm.mp4e.as_deref_mut().map(|e| e as &mut dyn Mp4Engine), v9: mmv9::out(&mut self.video.v9, &mut self.video.v9w), cart: self.video.cartw.as_deref_mut(), par , fork }),
                        }
                    }
                    if on && vm > 0 {
                        for i in 0..n {
                            add_stereo!(i, i32::from(mv[i]) * 55 / 256 * vm / 100, i32::from(ml[i]) * 55 / 256 * vm / 100, i32::from(mr[i]) * 55 / 256 * vm / 100, Ch::Mmx);
                        }
                    }
                }
            }
            // MSX-AUDIO: 프레임 끝까지 만들고 48 kHz 로 (가까운 표본 고르기 → 선형 보간, 음량 ×2.72)
            // 자리마다 자기 채널: 자리 0 = M-A, 자리 1 = M-A2 (카트리지 하나 = 채널 하나)
            let fs = self.frame_start;
            for (a, (ch, vol)) in self.ext.msx_audio.iter_mut().zip([(Ch::Ma, self.sound.vol_ma), (Ch::Ma2, self.sound.vol_ma2)]) {
                if !a.on() {
                    continue;
                }
                a.sync(now, fs);
                if self.sound.fm_sinc && a.opl_pos > 0 && n > 0 {
                    // 창 사인: 이번 프레임 입력 앞에 지난 프레임 끝 16 표본을 붙여 두고, 출력 표본마다 앞 16 표본을 씀 (입력 8 표본 늦게 나옴)
                    let pos = a.opl_pos;
                    let at = |a: &crate::spcart::MsxAudio<'_>, j: isize| -> i32 { if j >= 0 { i32::from(a.opl_buf[j as usize]) } else { i32::from(a.opl_tail[(16 + j) as usize]) } };
                    if vol > 0 {
                        for i in 0..n {
                            let num = i * pos;
                            let (ix, fr) = ((num / n) as isize, num % n);
                            let mut s = [0i32; 16];
                            for (k, x) in s.iter_mut().enumerate() {
                                *x = at(a, ix - 15 + k as isize);
                            }
                            let v = self.sound.sinc.apply(fr * 256 / n, &s);
                            add_mono!(i, v * 272 / 100 * i32::from(vol) / 100, ch);
                        }
                    }
                    let mut nt = [0i16; 16];
                    for (k, x) in nt.iter_mut().enumerate() {
                        *x = at(a, pos as isize - 16 + k as isize) as i16;
                    }
                    a.opl_tail = nt;
                } else if vol > 0 && a.opl_pos > 0 && n > 0 {
                    let pos = a.opl_pos as u32;
                    for i in 0..n {
                        let num = i as u32 * pos;
                        let (ix, fr) = ((num / n as u32) as usize, (num % n as u32) as i32);
                        let nx = if ix + 1 < a.opl_pos { ix + 1 } else { ix };
                        let (y0, y1) = (i32::from(a.opl_buf[ix]), i32::from(a.opl_buf[nx]));
                        let v = y0 + (y1 - y0) * fr / n as i32;
                        add_mono!(i, v * 272 / 100 * i32::from(vol) / 100, ch);
                    }
                }
                a.opl_pos = 0;
            }
            // MSX-MUSIC: 49,716 Hz → 48 kHz (정수 누산 + 앞뒤 표본 선형 보간, 오래 무음이면 계산 생략 — 9.0.23 4.0.14)
            if self.main_opll_on() && self.sound.vol_mm > 0 {
                for i in 0..n {
                    self.ext.music.opll_acc += 3_579_545 / 72;
                    while self.ext.music.opll_acc >= 48_000 {
                        self.ext.music.opll_acc -= 48_000;
                        self.ext.music.opll_prev = self.ext.music.opll_last;
                        let mu_ = &mut self.ext.music;
                        if self.sound.fm_sinc {
                            mu_.hist.copy_within(1.., 0); // 새 표본이 들어오면 앞으로 한 칸 (아래에서 채움)
                        }
                        if self.ext.music.opll_quiet < 8192 {
                            self.ext.music.opll_last = i32::from(self.ext.music.alt.calc(&mut self.ext.music.opll));
                            // 세부 믹서로 줄을 꺼서 조용한 것은 "쉼" 으로 보지 않음
                            if self.ext.music.opll_last != 0 || self.ext.music.alt.line_held(&self.ext.music.opll) {
                                self.ext.music.opll_quiet = 0;
                            } else {
                                self.ext.music.opll_quiet += 1;
                            }
                        } else {
                            self.ext.music.opll_last = 0;
                        }
                        if self.sound.fm_sinc {
                            self.ext.music.hist[15] = self.ext.music.opll_last;
                        }
                    }
                    let os = if self.sound.fm_sinc {
                        self.sound.sinc.apply((self.ext.music.opll_acc * 256 / 48_000) as usize, &self.ext.music.hist)
                    } else {
                        self.ext.music.opll_prev + (self.ext.music.opll_last - self.ext.music.opll_prev) * (self.ext.music.opll_acc >> 5) as i32 / 1500
                    };
                    add_mono!(i, os * 548 * i32::from(self.sound.vol_mm) / 20000, Ch::Mm);
                }
            }
            };
            match (fork, split) {
                _ if piped => rest(), // 이 프레임 MIDI 는 맡김 길이 이미 `mo` 에 담았다 (음원은 일꾼에 있거나 방금 돌려받음)
                (Some(f), Some(devs)) => synth.render_frame_split(n, &mut mo, devs, f, &mut rest),
                (Some(f), None) if f.lanes() < 2 && f.clock_hz() > 0 => {
                    // 일꾼이 없다: 이 코어가 합성하므로 걸린 시간을 재어 감당 못 하면 MIDI 소리를 끈다 (MidiSynth::shed_watch)
                    let t0 = f.clock();
                    synth.render_frame(n, &mut mo);
                    synth.shed_watch(f.clock().wrapping_sub(t0), f.clock_hz());
                    rest();
                }
                (Some(f), None) => f.join(0, &mut || synth.render_frame(n, &mut mo), &mut rest),
                (None, _) => {
                    synth.render_frame(n, &mut mo);
                    rest();
                }
            }
        }
        self.ext.synth = synth;
        if heavy_gs || heavy_mt {
            // 무거운 롬 음원을 맡김 길 없이 만들었다 (MSX 가 합성을 기다림 — 진단 `PipeStat::inline`)
            self.ext.synth.pipe_stat.inline = self.ext.synth.pipe_stat.inline.saturating_add(1);
        }
        if let Some(f) = self.ext.fork.0 {
            f.mark(2);
        }
        {
            let pk = |a: &[i32], b: &[i32]| a.iter().chain(b).map(|x| x.abs()).max().unwrap_or(0);
            let peak = if mo.any { pk(&mo.ml[..n], &mo.mr[..n]) } else { 0 }.max(if mo.soft { pk(&mo.dl[..n], &mo.dr[..n]) } else { 0 });
            let sy = &mut self.ext.synth;
            let idle = sy.midi_idle_frames != idle0;
            let shed = sy.shed || shed0;
            sy.gap_watch(peak, piped, idle, shed);
        }
        // MIDI 단자에 꽂힌 기계들(9.0.23 `midi_mix_job`): 기계마다 음량·좌우·끄기를 거친 합 → MIDI 채널(음량은 `vm`).
        if self.ext.synth.midibus.is_some() {
            let v = i32::from(self.sound.vol_midi);
            if mo.any && v > 0 {
                for i in 0..n {
                    let (l, r) = (mo.ml[i] * v / 100, mo.mr[i] * v / 100);
                    midi_in.stereo(i, (l + r) / 2, l, r, Ch::Midi as usize);
                }
            }
        }
        // 소프트웨어 MIDI 음원(GM FM) 한 대(`GM_INST_SOLO`): 이번 프레임 분량을 좌우로 섞음 — 기계 틀이 없을 때
        if mo.soft {
            let v = i32::from(self.sound.vol_midi);
            if v > 0 {
                for i in 0..n {
                    let (l, r) = (mo.dl[i] * v / 100, mo.dr[i] * v / 100);
                    midi_in.stereo(i, (l + r) / 2, l, r, Ch::Midi as usize);
                }
            }
        }
        // 판 두 장을 내놓는다. 섞기는 믹서가 — 바깥(`ext_mix`, 셸의 고리)이 믹서를 가지면 여기서는 안 섞는다 (믹서는 MSX 밖 기계, 마스터님 2026-12-12)
        let snd = &mut self.sound;
        (snd.boards.msx, snd.boards.midi) = (msx_in, midi_in);
        snd.audio_n = n;
        if !snd.ext_mix {
            snd.mix_down();
        }
    }
}

impl<O: IoObserver> Devices for Msx<'_, O> {
    fn io_dev_max(&self) -> u8 {
        IoDev::Av as u8
    }

    fn event(&mut self, c: &mut Ctx<'_, '_>, ev: Event) {
        if ev == Event::Geo3d {
            self.g3_event(c);
        }
    }

    fn single_step(&self) -> bool {
        self.media.ide_compat || self.io.tape.loaded()
    }

    fn mem_hide(&mut self, c: &mut Ctx<'_, '_>, _a: u16) -> Option<u8> {
        // 9.0.23: 기종의 디스크 롬이 4000h 페이지에 보이면 "AB" 머리를 FFh 로 (turbo R DOS2 롬 칸은 슬롯 정보가 없어 아직 안 숨김)
        if self.media.fdc_kind == 0 {
            return None;
        }
        let ps = usize::from((c.mem.primary >> 2) & 3);
        let sub = c.mem.subslotted[ps];
        let ss = if sub { usize::from((c.mem.subslot[ps] >> 2) & 3) } else { 0 };
        (ps == self.media.fdc_ps && (!sub || ss == self.media.fdc_ss)).then_some(0xFF)
    }

    fn pre_step(&mut self, cpu: &mut Z80, mem: &mut MemoryMap<'_>) -> bool {
        if self.media.vhd_pending != 0 && self.vhd_service(cpu, mem) {
            return true; // 가상 하드 읽기가 아직 — 이 명령은 미루고 다시 (호스트가 USB 에서 가져오는 동안 CPU 는 멈춰 있음)
        }
        let brk = self.io.kbd[6] & 2 == 0 && self.io.kbd[7] & 0x10 == 0; // Ctrl+STOP
        if self.io.tape.trap(cpu, mem, brk) {
            return true;
        }
        if self.media.ide_compat {
            self.ide_chput_guard(cpu, mem);
        }
        false
    }

    fn hold_keeps_time(&self) -> bool {
        // 가상 하드(VHD) 하이퍼콜이 USB 읽기를 기다리는 중 — CPU 만 세우고 MSX 시계는 흘린다 (소리 칩이 계속 표본을 만듦)
        // 테이프를 정지해 둔 동안도 같다
        self.media.vhd_pending != 0 || self.io.tape.waiting()
    }

    fn r800_delays(&self, mem: &MemoryMap<'_>) -> Option<[u8; 4]> {
        self.io.tr.s1990.then(|| self.r800_delays_of(mem))
    }

    fn io_owns(&self, dev: u8, p: u8) -> bool {
        let Some(dev) = IoDev::from_u8(dev) else { return false };
        match dev {
            IoDev::Vdp => p & 0xFC == 0x98,
            IoDev::Vdp9c => p == 0x9C && self.video.vdp.v9968,
            IoDev::Geo3d => (p == 0x9D || p == 0x9F) && self.ext.geo3d.is_some() && self.video.vdp.v9968,
            IoDev::Fmtd => self.ext.fmd.is_some() && ((0x14..=0x1D).contains(&p) || p == 0xA4 || p == 0xA5),
            IoDev::Mvsnd => (0x2C..=0x2F).contains(&p) && self.mmedia_on(),
            IoDev::Mmvid => (0x24..=0x27).contains(&p) && self.mmvid_on(),
            IoDev::VgmSvc => (p == 0x1E || p == 0x1F) && self.ext.vgs.is_some(),
            IoDev::Vhd => (0x3A..=0x3F).contains(&p) && self.vhd_on(),
            IoDev::Av => self.io.av && (0xF5..=0xF7).contains(&p),
            // 9.0.23 은 Zemina 90·MegaRAM 카트리지가 있을 때만 사슬에 넣는다 — 여기서는 늘 두고 카트리지가 없으면 아무 일도 안 함(결과 같음)
            IoDev::Zem90 => p == 0x77 || (p == 0 && self.cart_of(Mapper::Multi30).is_some()),
            IoDev::MegaRam => p == 0x8E,
            IoDev::Psg2 => (0x10..=0x12).contains(&p),
            IoDev::Rtc => p == 0xB4 || p == 0xB5,
            IoDev::SysId => (0x40..=0x42).contains(&p),
            IoDev::Psg => (0xA0..=0xA2).contains(&p),
            IoDev::Ppi => (0xA8..=0xAB).contains(&p),
            IoDev::Mapper => p >= 0xFC,
            IoDev::Fdc63 => self.media.fdc_kind == 63 && p & 0xF8 == 0xD0,
            IoDev::Kanji => self.io.kanji.1 != 0 && (0xD8..=0xDB).contains(&p),
            IoDev::Opll => p == 0x7C || p == 0x7D,
            IoDev::Opl4 => self.ms_installed() && (p == 0x7E || p == 0x7F || (0xC4..=0xC7).contains(&p)),
            IoDev::Makoto => self.ext.makoto.present() && (0x14..=0x17).contains(&p),
            IoDev::Midi => self.io.midi.on && matches!(p, 0xE8 | 0xE9 | 0xEA | 0xEC..=0xEF),
            IoDev::Prn => p == 0x90 || p == 0x91,
            IoDev::Joyrex => self.ext.joyrex.on && p == 0xF0,
            IoDev::F4 => self.io.f4 != 0 && p == 0xF4,
            IoDev::Mat => self.sys.mat_on && p & 0xF0 == 0x40,
            IoDev::Y8950 => self.ma_owns(p),
            IoDev::S1990 => self.io.tr.s1990 && (p == 0xE4 || p == 0xE5),
            IoDev::TrTimer => self.io.tr.timer && (p == 0xE6 || p == 0xE7),
            IoDev::TrPause => self.io.tr.pause && p == 0xA7,
            IoDev::Pcm => self.io.tr.pcm && (p == 0xA4 || p == 0xA5),
            IoDev::Beer => p & 0xFC == 0x30 && self.cart_of(Mapper::BeerIde).is_some(),
            IoDev::Gide => p & 0xF0 == 0x60 && p & 0x0C != 0 && self.cart_of(Mapper::Gide).is_some(),
            IoDev::Hbi55 => p & 0xFC == 0xB0 && self.cart_of(Mapper::Hbi55).is_some(),
            IoDev::Rs232 => p & 0xF8 == 0x80 && self.cart_of(Mapper::Rs232).is_some(),
            IoDev::Gouda => p & 0xFC == 0x34 && p & 3 != 3 && self.cart_of(Mapper::Gouda).is_some(),
            IoDev::Net => self.ext.net.card.owns(u16::from(p)),
            IoDev::MmMidi => self.mm_midi().is_some_and(|u| u.owns(p)),
            IoDev::V9990 => p & 0xF0 == 0x60 && self.video.v9.is_some(),
        }
    }

    fn io_read(&mut self, c: &mut Ctx<'_, '_>, dev: u8, port: Port) -> Option<u8> {
        let p = port.low();
        let dev = IoDev::from_u8(dev)?;
        match dev {
            IoDev::Vdp => {
                // 9.0.23 ior_vdp
                self.vdp_sync(c.now);
                if c.r800 {
                    self.r800_vdp_wait(c);
                }
                match p {
                    0x98 => Some(self.video.vdp.read_data()),
                    0x99 => {
                        self.video.vdp.hr = c.now - self.video.line_start > Cycles::new(180); // 줄 끝 부분이 수평 귀선
                        let sel = self.video.vdp.reg[15] & 15;
                        let mut s = self.video.vdp.read_status();
                        self.sync_vdp(c);
                        if sel == 2 && self.video.vdp.v9938 && c.now < self.video.vdp_busy_until {
                            s |= 0x01; // 명령 실행 중 (CE)
                        }
                        Some(s)
                    }
                    _ => Some(0xFF), // 9Ah·9Bh 읽기
                }
            }
            IoDev::Vdp9c => {
                // 9.0.23 ior_vdp9c
                self.vdp_sync(c.now);
                Some(self.video.vdp.read_9c())
            }
            IoDev::Fmtd => {
                // 9.0.23 ior_fmtd
                let el = c.now - self.frame_start;
                if p == 0xA4 || p == 0xA5 {
                    // turbo R PCM 포트 흉내 (turbo R 이 아닌 기종에서만 여기까지 옴)
                    return Some(if p == 0xA4 { ((c.now.wrapping_sub(self.io.tr.pcm_ref).get() / 228) & 3) as u8 } else { self.io.tr.pcm_ctrl & 0x1F });
                }
                let al = (0x14..=0x17).contains(&p);
                if al && self.makoto_on() {
                    return None; // Makoto 가 대신 받음
                }
                let d = self.ext.fmd.as_deref_mut()?;
                d.sync(el);
                Some(d.port_read(p, al))
            }
            IoDev::VgmSvc => {
                // 9.0.23 ior_vgmsvc: 1Fh = 확인 글자 "XVG1", 1Eh = 곡 파일 버퍼
                let on = self.ext.fmd.is_some();
                Some(self.ext.vgs.as_deref_mut()?.read(p, on))
            }
            IoDev::Mmvid => {
                // 9.0.23 ior_mmvid
                if !self.mmvid_on() {
                    return None;
                }
                let u = self.ext.mm.mmu.as_deref_mut()?;
                let v = self.ext.mm.mmv.as_deref_mut()?;
                Some(v.read(p, u))
            }
            IoDev::Mvsnd => {
                // 9.0.23 ior_mvsnd
                if !self.mmedia_on() {
                    return None;
                }
                Some(self.ext.mm.mvs.as_deref_mut()?.read(p))
            }
            IoDev::Geo3d => {
                // 9.0.23 ior_geo3d
                let g = self.ext.geo3d.as_deref_mut()?;
                Some(g.read(u8::from(p == 0x9F)))
            }
            IoDev::Zem90 => None,
            IoDev::MegaRam => {
                // 9.0.23 ior_megaram: MegaRAM 쓰기 모드
                self.cart_of(Mapper::MegaRam)?;
                for cart in self.slots.carts.iter_mut().flatten().filter(|x| x.mapper == Mapper::MegaRam) {
                    cart.mram_we = true;
                }
                Some(0xFF)
            }
            // 12h: Dual MSX PSG 카트리지면 두 번째 PSG 의 선택된 레지스터, 아니면 FFh (9.0.23 `ior_psg2`)
            // (Yamanooto·MFR SCC+ 의 PSG 는 읽기 선이 없어 대답하지 않음)
            IoDev::Psg2 => (p == 0x12).then(|| if self.dual_on() { self.ext.dual.psg.reg[usize::from(self.ext.dual.psg.sel & 0x0F)] } else { 0xFF }),
            IoDev::Rtc => self.io.rtc.io_read(p, c.now),
            IoDev::F4 => Some(self.io.f4_status),
            // F5h 는 쓰기 전용, F6h·F7h 는 F5h 비트 3 이 켜졌을 때만 (주인 표는 고정이라 여기서 거름)
            IoDev::Av => (p != 0xF5 && self.io.av_reg[0] & 0x08 != 0).then(|| self.io.av_reg[usize::from(p - 0xF5)]),
            IoDev::Mat => self.mat_sel().then(|| self.mat_read(p)),
            IoDev::SysId => {
                let on = self.io.s1985 && self.io.sw_id == 0xFE;
                match p {
                    0x40 if self.mat_sel() => None, // Matsushita(ID 8)가 ~8 을 답한다
                    0x40 => Some(if on { !0xFE } else { 0xFF }),
                    0x42 => Some(if on { self.io.s1985_ram[usize::from(self.io.s1985_addr & 15)] } else { 0xFF }),
                    _ => None,
                }
            }
            IoDev::Psg => (p == 0xA2).then(|| self.psg_read(c.now)),
            IoDev::Ppi => match p {
                0xA8 => Some(c.mem.primary),
                0xA9 => {
                    let row = usize::from(self.io.ppi_c & 0x0F);
                    if row < 11 {
                        self.io.row_reads[row] = self.io.row_reads[row].wrapping_add(1);
                    }
                    Some(if row < 11 { self.io.kbd[row] } else { 0xFF })
                }
                0xAA => Some(self.io.ppi_c),
                _ => None,
            },
            IoDev::Mapper => {
                // 9.0.23 ior_mapper: 매퍼 크기의 비트 밖은 1 (S1985 는 아래 5비트 + 위 3비트 1)
                let m = &self.sys.mapper;
                Some(if m.size == 0 {
                    0xFF
                } else if self.io.s1985 {
                    (m.reg[usize::from(p - 0xFC)] & 0x1F) | 0xE0
                } else {
                    m.reg[usize::from(p - 0xFC)] | !((m.size / 16384 - 1) as u8)
                })
            }
            IoDev::Opll => None,
            IoDev::Opl4 => {
                if self.ext.moon.sw_off {
                    return None;
                }
                self.ms_sync(c.now);
                let ram = self.ext.moon.moon_ram.as_deref_mut()?;
                let mem = Opl4Mem { rom: self.ext.moon.moon_rom, ram };
                Some(if p == 0x7E || p == 0x7F { self.ext.moon.opl4.read_wave(p & 1, &mem) } else { self.ext.moon.opl4.read_fm(p - 0xC4) })
            }
            IoDev::Makoto => {
                // 9.0.23 ior_makoto: 칩을 지금까지 돌린 뒤 읽고, 읽기가 상태 깃발을 지울 수 있어 IRQ 선도 맞춤
                if self.ext.makoto.sw_off {
                    return None;
                }
                let v = self.ext.makoto.read((c.now - self.frame_start).get(), p)?;
                c.irq.set(IrqLine::Makoto, self.ext.makoto.irq());
                Some(v)
            }
            IoDev::Midi => {
                // 9.0.23 ior_midi: 읽기가 RxRDY 를 지울 수 있어 IRQ 선도 맞춤
                let v = self.io.midi.read(c.now.get(), p);
                c.irq.set(IrqLine::Midi, self.io.midi.irq());
                v
            }
            // 9.0.23 ior_prn: 90h 만 (91h 읽기는 사슬 다음으로)
            IoDev::Prn => (p == 0x90).then(|| self.io.printer.read_status()),
            IoDev::Y8950 => {
                // 그 포트 묶음을 받는 첫 자리 (둘이 같은 묶음이면 실기는 버스가 부딪힘 — 앞 자리 값). 아무도 안 받으면 FFh (FS-CA1 이 그 묶음을 끔)
                let bit = 1u8 << ((p >> 1) & 1);
                let Some(k) = (0..MSX_AUDIO_MAX).find(|&k| self.ma_ports(k) & bit != 0) else { return Some(0xFF) };
                let fs = self.frame_start;
                let a = &mut self.ext.msx_audio[k];
                a.sync(c.now, fs);
                a.opl.as_deref().map(|o| if p & 1 == 0 { o.status() | 0x06 } else { o.read_io() }) // MSX-AUDIO 상태(비트 1·2 는 늘 1)
            }
            IoDev::S1990 => Some(if p == 0xE4 {
                self.io.tr.reg
            } else {
                match self.io.tr.reg {
                    6 => self.io.tr.cpu,
                    5 if self.sys.fw_switch => 0x40, // 레지스터 5 비트 6 = 내장 소프트웨어(펌웨어 롬 27·68)를 붙였다 (9.0.23 `msx_fw_turbor`)
                    _ => 0,
                }
            }),
            IoDev::TrTimer => {
                let t = (c.now.wrapping_sub(self.io.tr.timer_base).get() / 14) as u32;
                Some(if p & 1 != 0 { (t >> 8) as u8 } else { t as u8 })
            }
            IoDev::TrPause => Some(0),
            IoDev::Pcm => Some(if p == 0xA4 { ((c.now.wrapping_sub(self.io.tr.pcm_ref).get() / 228) & 3) as u8 } else { self.io.tr.pcm_ctrl & 0x1F }),
            IoDev::Beer => Some(self.beer_read(p)),
            IoDev::Hbi55 => {
                let n = self.cart_of(Mapper::Hbi55)?;
                self.slots.carts[n].as_ref().map(|c| c.hbi55_read(p))
            }
            IoDev::Rs232 => {
                // 9.0.23 ior_rs232: 읽기가 RxRDY 를 지울 수 있어 IRQ 선도 맞춤
                let n = self.cart_of(Mapper::Rs232)?;
                let r = &mut self.slots.carts[n].as_mut()?.rs;
                let v = r.read(c.now.get(), p);
                c.irq.set(IrqLine::Rs232, r.irq());
                Some(v)
            }
            IoDev::Gouda => Some(match p & 3 {
                // 9.0.23 ior_gouda: 34h = 보조 상태, 35h = 레지스터, 36h = 0xB0
                0 => self.media.scsi.read_aux(),
                1 => self.with_scsi(|s, d| s.read_ctrl(d)),
                _ => 0xB0,
            }),
            IoDev::Net => {
                // 9.0.23 ior_net (읽기는 IRQ 깃발을 안 바꿈)
                let now = c.now;
                Some(self.with_net(|n, h| n.io_read(h, Port::from(p), now)))
            }
            IoDev::MmMidi => {
                // 9.0.23 ior_mmmidi: 읽기가 RxRDY 를 지울 수 있어 IRQ 선도 맞춤
                let u = self.mm_midi_mut()?;
                let v = u.read(c.now.get(), p);
                c.irq.set(IrqLine::MmMidi, u.irq(c.now.get()));
                v
            }
            IoDev::Gide => Some(self.gide_read(p & 0x0F)),
            IoDev::V9990 => {
                let tick = ((c.now - self.video.line_start).get() * 2736 / TPL as u64).min(2735) as i32;
                let v9 = self.video.v9.as_mut()?;
                let r = v9.read(p & 15, tick);
                c.irq.set(IrqLine::V9990, v9.irq());
                Some(r)
            }
            IoDev::Kanji => {
                // 9.0.23 ior_kanji: D9h = 1번 글꼴(0 부터), DBh = 2번(128 KiB 부터). 읽을 때마다 아래 5비트 +1(32 바이트 안에서 돎)
                if p != 0xD9 && p != 0xDB {
                    return None;
                }
                let (k, base) = if p == 0xD9 { (0, 0) } else { (1, 0x20000u32) };
                let (first, size) = self.io.kanji;
                let a = self.io.kanji_a[k];
                let off = base + a;
                let v = if off < size { c.mem.block(first + (off >> 13) as u16)[(off & 0x1FFF) as usize] } else { 0xFF };
                self.io.kanji_a[k] = (a & !0x1F) | ((a + 1) & 0x1F);
                Some(v)
            }
            IoDev::Fdc63 => {
                // 9.0.23 ior_fdc63: 0~3 FDC, 4 = 비트 7 IRQ · 비트 6 DRQ 가 0 일 때 1, 그 밖 FFh
                let r = p & 7;
                Some(if r < 4 {
                    self.media.fdc.read(r, c.now.get())
                } else if r == 4 {
                    self.media.fdc.poll(c.now.get());
                    (if self.media.fdc.irq { 0x80 } else { 0 }) | (if self.media.fdc.drq { 0x3F } else { 0x7F })
                } else {
                    0xFF
                })
            }
            _ => None,
        }
    }

    fn io_write(&mut self, c: &mut Ctx<'_, '_>, dev: u8, port: Port, v: u8) -> bool {
        let p = port.low();
        let Some(dev) = IoDev::from_u8(dev) else { return false };
        if self.snd_watch(dev, p, v) {
            return false;
        }
        match dev {
            IoDev::Vdp => {
                // 9.0.23 iow_vdp
                self.vdp_sync(c.now);
                if c.r800 {
                    self.r800_vdp_wait(c);
                }
                match p {
                    0x98 => self.video.vdp.write_data(v),
                    0x99 => {
                        self.video.vdp.line_t = self.vdp_line_t(c);
                        self.video.vdp.late_defer = c.r800;
                        self.video.vdp.write_ctrl(v);
                        self.vdp_after_ctrl(c);
                    }
                    0x9A => self.video.vdp.write_palette(v),
                    _ => {
                        self.video.vdp.line_t = self.vdp_line_t(c);
                        self.video.vdp.late_defer = c.r800;
                        self.video.vdp.write_indirect(v);
                        self.vdp_after_ctrl(c);
                    }
                }
                true
            }
            IoDev::Vdp9c => {
                // 9.0.23 iow_vdp9c
                self.vdp_sync(c.now);
                self.video.vdp.write_9c(v);
                self.sync_vdp(c);
                true
            }
            IoDev::Fmtd => {
                // 9.0.23 iow_fmtd
                let el = c.now - self.frame_start;
                if p == 0xA4 || p == 0xA5 {
                    // turbo R PCM 포트 흉내: A4h = DAC 값, A5h = 제어
                    if p == 0xA5 {
                        self.io.tr.pcm_ctrl = v;
                        return true;
                    }
                    let Some(d) = self.ext.fmd.as_deref_mut() else { return false };
                    d.sync(el);
                    self.io.tr.pcm_ref = c.now;
                    d.c.dac_v = i32::from(v);
                    d.c.dac_en = 1;
                    return true;
                }
                let al = (0x14..=0x17).contains(&p);
                if al && self.makoto_on() {
                    return false;
                }
                let Some(d) = self.ext.fmd.as_deref_mut() else { return false };
                d.sync(el);
                d.port_write(p, v, al);
                true
            }
            IoDev::Vhd => {
                // 9.0.23 iow_vhd: 하이퍼콜. 레지스터·메모리는 CPU 가 이 명령을 끝낸 뒤 pre_step 에서 읽고 씀
                self.media.vhd_pending = p;
                true
            }
            IoDev::VgmSvc => {
                // 9.0.23 iow_vgmsvc: 1Fh = 명령, 1Eh = 곡 파일 버퍼
                let Some(g) = self.ext.vgs.as_deref_mut() else { return false };
                g.write(p, v, self.ext.fmd.as_deref_mut());
                true
            }
            IoDev::Mmvid => {
                // 9.0.23 iow_mmvid
                if !self.mmvid_on() {
                    return false;
                }
                let Some(u) = self.ext.mm.mmu.as_deref_mut() else { return false };
                let Some(vid) = self.ext.mm.mmv.as_deref_mut() else { return false };
                let text = self.ext.mm.text_font.map(|s| (s, self.ext.mm.text_font_big));
                let vols = if self.slots.carts.iter().flatten().any(|c| c.mapper == Mapper::Vhd) { self.media.vhd_vols.as_deref() } else { None };
                match self.ext.mm.usb_host.as_deref_mut() {
                    Some(h) => vid.write(p, v, &mut VidDev { usb: u, host: &mut DiskHost { inner: h, vols, vhd: &self.media.vhd, img: &mut self.media.img_vol, fdc: &self.media.fdc, hd: self.media.img_io.as_deref_mut().map(|h| h as &mut dyn SectorIo) }, avail: true, vdp: &mut self.video.vdp, snd: self.ext.mm.mvs.as_deref_mut(), text, mp4: self.ext.mm.mp4e.as_deref_mut().map(|e| e as &mut dyn Mp4Engine), v9: mmv9::out(&mut self.video.v9, &mut self.video.v9w), cart: self.video.cartw.as_deref_mut(), par: None, fork: self.ext.fork.0 }),
                    None => vid.write(p, v, &mut VidDev { usb: u, host: &mut NoUsb, avail: false, vdp: &mut self.video.vdp, snd: self.ext.mm.mvs.as_deref_mut(), text, mp4: self.ext.mm.mp4e.as_deref_mut().map(|e| e as &mut dyn Mp4Engine), v9: mmv9::out(&mut self.video.v9, &mut self.video.v9w), cart: self.video.cartw.as_deref_mut(), par: None, fork: self.ext.fork.0 }),
                }
                true
            }
            IoDev::Mvsnd => {
                // 9.0.23 iow_mvsnd
                if !self.mmedia_on() {
                    return false;
                }
                let Some(d) = self.ext.mm.mvs.as_deref_mut() else { return false };
                // 긴 이름 조회(08h·0Dh)는 MSX DOS 드라이브도 봄: 영상 쪽처럼 호스트를 감쌈 (다른 명령은 그대로)
                let asks_name = p & 3 == 0 && matches!(v, 0x08 | 0x0D);
                let vols = if asks_name && self.slots.carts.iter().flatten().any(|c| c.mapper == Mapper::Vhd) { self.media.vhd_vols.as_deref() } else { None };
                match (self.ext.mm.mmu.as_deref(), self.ext.mm.usb_host.as_deref_mut()) {
                    (Some(u), Some(h)) if asks_name => {
                        let mut host = DiskHost { inner: h, vols, vhd: &self.media.vhd, img: &mut self.media.img_vol, fdc: &self.media.fdc, hd: self.media.img_io.as_deref_mut().map(|h| h as &mut dyn SectorIo) };
                        d.write_f(p, v, Some(&mut UsbFile { mmu: u, host: &mut host } as &mut dyn MvFile));
                    }
                    (Some(u), Some(h)) => d.write_f(p, v, Some(&mut UsbFile { mmu: u, host: h } as &mut dyn MvFile)),
                    _ => d.write(p, v),
                }
                true
            }
            IoDev::Geo3d => {
                // 9.0.23 iow_geo3d: RUN 이 시작되면 명령을 VDP 가 놀 때 하나씩 넣는 사건을 예약
                let Some(g) = self.ext.geo3d.as_deref_mut() else { return false };
                g.write(u8::from(p == 0x9F), v);
                if g.busy() && !c.sched.pending(Event::Geo3d) {
                    c.sched.set(Event::Geo3d, c.now + Cycles::new(1));
                }
                true
            }
            IoDev::Zem90 => {
                // 9.0.23 iow_zem90: Zemina 90 in 1 세그먼트. 포트 00h 는 AlAlamiah 30-in-1 (9.0.23 에 없음)
                if p == 0 {
                    for cart in self.slots.carts.iter_mut().flatten().filter(|x| x.mapper == Mapper::Multi30) {
                        cart.bank[0] = v & 0x1F;
                        cart.map(c.mem);
                    }
                    c.remap = true;
                    return true;
                }
                if self.cart_of(Mapper::Zemina90).is_none() {
                    return false;
                }
                for cart in self.slots.carts.iter_mut().flatten().filter(|x| x.mapper == Mapper::Zemina90) {
                    let seg = v & 0x3F;
                    let nxt = if v & 0x80 != 0 { seg + 1 } else { seg };
                    cart.bank = [seg * 2, seg * 2 + 1, nxt * 2, nxt * 2 + 1];
                    if v & 0x40 != 0 {
                        cart.bank.swap(2, 3);
                    }
                    cart.map(c.mem);
                }
                c.remap = true;
                true
            }
            IoDev::MegaRam => {
                // 9.0.23 iow_megaram: 뱅크 선택 모드
                if self.cart_of(Mapper::MegaRam).is_none() {
                    return false;
                }
                for cart in self.slots.carts.iter_mut().flatten().filter(|x| x.mapper == Mapper::MegaRam) {
                    cart.mram_we = false;
                }
                true
            }
            // 10h·11h: PSG 를 가진 카트리지마다 자기 칩에 (없으면 받는 곳 없이 끝 — 9.0.23 과 같이 사슬은 여기서 멈춤)
            IoDev::Psg2 => match p {
                0x10 | 0x11 => {
                    self.psg2_out(c.now, p, v);
                    true
                }
                _ => false,
            },
            IoDev::Rtc => {
                self.io.rtc.io_write(p, v, c.now);
                true
            }
            IoDev::F4 => {
                // 9.0.23 iow_f4: 반전형(종류 34)은 v|7Fh, 아니면 비트 5 는 그대로·비트 7·5 만 v 에서
                self.io.f4_status = if self.io.f4 == 2 { v | 0x7F } else { (self.io.f4_status & 0x20) | (v & 0xA0) };
                true
            }
            IoDev::Av => {
                // 쓰기는 늘 받음: 확장 롬은 F5h 를 켜기 전에 F7h 에 기본값 D3h 를 씀
                self.io.av_reg[usize::from(p - 0xF5)] = v;
                true
            }
            IoDev::Mat => {
                // 9.0.23 iow_mat: 41h~4Fh 만(40h 는 System ID 몫), ID 8 이 골라졌을 때만
                if p & 0x0F != 0 && self.mat_sel() {
                    self.mat_write(p, v);
                    true
                } else {
                    false
                }
            }
            // System ID 가 먼저 사슬에 있으므로 Matsushita 가 골라졌으면 41h~4Fh 쓰기는 넘긴다 (9.0.23 은 Matsushita 가 앞)
            IoDev::SysId if p != 0x40 && self.mat_sel() => false,
            IoDev::SysId => {
                let on = self.io.s1985 && self.io.sw_id == 0xFE;
                match p {
                    0x40 => self.io.sw_id = v,
                    0x41 if on => self.io.s1985_addr = v,
                    0x42 if on => self.io.s1985_ram[usize::from(self.io.s1985_addr & 15)] = v,
                    _ => {}
                }
                true
            }
            IoDev::Psg => match p {
                0xA0 => {
                    self.sound.psg.sel = v & 0x0F;
                    self.yam_echo_out(c.now, p, v); // Yamanooto ECHO
                    true
                }
                0xA1 => {
                    self.yam_echo_out(c.now, p, v);
                    if self.ext.y8960.as_ref().is_some_and(|y| y.core.psg_high()) {
                        return true; // 내장 Y8960 의 SSG2·게인·팬 (10h 이상) — 본체 PSG 것이 아님
                    }
                    self.sound.psg.sync(c.now);
                    if self.sound.psg.sel == 15 && self.io.mouse_port >= 0 {
                        self.mouse_pin_changed(c.now, v);
                    }
                    self.sound.psg.write(self.sound.psg.sel, v);
                    true
                }
                _ => false,
            },
            IoDev::Ppi => match p {
                0xA8 => {
                    c.mem.primary = v;
                    c.remap = true;
                    true
                }
                0xAA => {
                    self.set_ppi_c(c.now, v);
                    true
                }
                0xAB => {
                    if v & 0x80 == 0 {
                        let bit = (v >> 1) & 7;
                        let pc = if v & 1 != 0 { self.io.ppi_c | (1 << bit) } else { self.io.ppi_c & !(1 << bit) };
                        self.set_ppi_c(c.now, pc);
                    }
                    true
                }
                _ => false,
            },
            IoDev::Mapper => {
                // 9.0.23 iow_mapper
                if self.sys.mapper.size != 0 {
                    self.sys.mapper.reg[usize::from(p - 0xFC)] = v;
                    self.sys.mapper.map(c.mem);
                    c.remap = true;
                }
                true
            }
            IoDev::S1990 => {
                if p == 0xE4 {
                    self.io.tr.reg = v;
                } else if self.io.tr.reg == 6 {
                    // 비트 5: 1 = Z80, 0 = R800. Z80 → R800 는 첫 쓰기에서 바뀌고, BIOS CHGCPU 의 OTIR 둘째 바이트(같은 명령 안)는 무시
                    if !(c.r800 && c.now.wrapping_sub(self.io.tr.switch_at) < Cycles::new(32)) {
                        let to_r800 = v & 0x20 == 0;
                        if to_r800 && !c.r800 {
                            self.io.tr.switch_at = c.now;
                        }
                        self.io.tr.cpu = v & 0x60;
                        c.cpu_switch = Some(CpuSwitch { r800: Some(to_r800), delay: self.r800_delays_of(c.mem) });
                    }
                }
                true
            }
            IoDev::TrTimer => {
                if p == 0xE6 {
                    self.io.tr.timer_base = c.now;
                }
                true
            }
            IoDev::TrPause => true,
            IoDev::Pcm => {
                if p == 0xA5 {
                    self.io.tr.pcm_ctrl = v;
                } else {
                    self.io.tr.pcm_ref = c.now; // A4h 쓰면 15.75 kHz 카운터 0부터 다시
                    if let Some(d) = self.ext.fmd.as_deref_mut() {
                        // FM Towns 가 켜져 있으면 DAC 값을 FM Towns 칩의 DAC 로도 (VGMPlay 가 YM2612 DAC 를 turbo R PCM 으로 보내므로 PCM 을 꺼도 소리가 남)
                        d.sync(c.now - self.frame_start);
                        d.c.dac_v = i32::from(v);
                        d.c.dac_en = 1;
                    }
                    self.sound.pcm.da = v;
                    if self.sound.pcm.n < PCM_MAX {
                        self.sound.pcm.t[self.sound.pcm.n] = (c.now - self.frame_start).get() as u32;
                        self.sound.pcm.v[self.sound.pcm.n] = v;
                        self.sound.pcm.n += 1;
                    }
                }
                true
            }
            IoDev::Opl4 => {
                self.ms_sync(c.now);
                if let Some(ram) = self.ext.moon.moon_ram.as_deref_mut() {
                    let mut mem = Opl4Mem { rom: self.ext.moon.moon_rom, ram };
                    if p == 0x7E || p == 0x7F {
                        self.ext.moon.opl4.write_wave(p & 1, v, &mut mem);
                    } else {
                        self.ext.moon.opl4.write_fm(p - 0xC4, v);
                        // 9.0.23 iow_opl4: 쓰자마자 sync_int — IRQ 리셋 직후 가짜 인터럽트가 한 번 더 들어오지 않게
                        c.irq.set(IrqLine::Opl4, self.ms_on() && self.ext.moon.opl4.irq());
                    }
                }
                true
            }
            IoDev::Makoto => {
                // 9.0.23 iow_makoto
                self.ext.makoto.write((c.now - self.frame_start).get(), p, v);
                c.irq.set(IrqLine::Makoto, self.ext.makoto.irq());
                true
            }
            IoDev::Midi => {
                let ok = self.io.midi.write(c.now.get(), self.frame_start.get(), p, v);
                c.irq.set(IrqLine::Midi, self.io.midi.irq());
                ok
            }
            IoDev::Prn => {
                self.io.printer.write(p, v);
                true
            }
            IoDev::Joyrex => {
                // 9.0.23 iow_joyrex: 칩을 지금까지 돌린 뒤 쓴다
                self.ext.joyrex.sn.sync(c.now);
                self.ext.joyrex.sn.write(v);
                true
            }
            IoDev::Y8950 => {
                // 그 포트 묶음을 받는 자리 모두 (버스에 같이 걸림)
                let bit = 1u8 << ((p >> 1) & 1);
                let fs = self.frame_start;
                for k in 0..MSX_AUDIO_MAX {
                    if self.ma_ports(k) & bit != 0 {
                        let a = &mut self.ext.msx_audio[k];
                        a.sync(c.now, fs);
                        if let Some(o) = a.opl.as_deref_mut() {
                            o.write_io(u32::from(p & 1), v);
                        }
                    }
                }
                true
            }
            IoDev::Opll => {
                self.opll_write(u32::from(p & 1), v);
                true
            }
            IoDev::Beer => {
                self.beer_write(p, v);
                true
            }
            IoDev::Hbi55 => {
                let Some(n) = self.cart_of(Mapper::Hbi55) else { return false };
                if let Some(c) = self.slots.carts[n].as_mut() {
                    c.hbi55_write(p, v);
                }
                true
            }
            IoDev::Rs232 => {
                // 9.0.23 iow_rs232: 쓴 뒤 IRQ 선을 맞춤
                let Some(n) = self.cart_of(Mapper::Rs232) else { return false };
                if let Some(cart) = self.slots.carts[n].as_mut() {
                    cart.rs.write(c.now.get(), p, v);
                    c.irq.set(IrqLine::Rs232, cart.rs.irq());
                }
                true
            }
            IoDev::V9990 => {
                if let Some(v9) = self.video.v9.as_mut() {
                    v9.write(p & 15, v);
                    c.irq.set(IrqLine::V9990, v9.irq());
                }
                true
            }
            IoDev::Gide => {
                self.gide_write(p & 0x0F, v);
                true
            }
            IoDev::MmMidi => {
                // 9.0.23 iow_mmmidi: 쓴 뒤 sync_int
                let fs = self.frame_start.get();
                let Some(u) = self.mm_midi_mut() else { return false };
                let ok = u.write(c.now.get(), fs, p, v);
                c.irq.set(IrqLine::MmMidi, u.irq(c.now.get()));
                ok
            }
            IoDev::Net => {
                // 9.0.23 iow_net: 쓴 뒤 sync_int
                let now = c.now;
                self.with_net(|n, h| n.io_write(h, Port::from(p), v, now));
                c.irq.set(IrqLine::Net, self.ext.net.card.irq_line());
                true
            }
            IoDev::Gouda => {
                // 9.0.23 iow_gouda: 34h = 레지스터 번호, 35h = 레지스터, 36h = 리셋
                match p & 3 {
                    0 => self.media.scsi.write_adr(v),
                    1 => self.with_scsi(|s, d| s.write_ctrl(d, v)),
                    _ => self.media.scsi.reset(),
                }
                true
            }
            IoDev::Kanji => {
                // 9.0.23 iow_kanji: D8/DA = 아래 주소(비트 5~10), D9/DB = 위 주소(비트 11~). 한글 256 KiB 롬은 D9 가 7비트
                let hi = u32::from(v & self.io.kanji_hi_mask) << 11;
                match p {
                    0xD8 => self.io.kanji_a[0] = (self.io.kanji_a[0] & 0x3F800) | (u32::from(v & 0x3F) << 5),
                    0xD9 => self.io.kanji_a[0] = (self.io.kanji_a[0] & 0x007E0) | hi,
                    0xDA => self.io.kanji_a[1] = (self.io.kanji_a[1] & 0x1F800) | (u32::from(v & 0x3F) << 5),
                    _ => self.io.kanji_a[1] = (self.io.kanji_a[1] & 0x007E0) | (u32::from(v & 0x3F) << 11),
                }
                true
            }
            IoDev::Fdc63 => {
                // 9.0.23 iow_fdc63: 0~3 FDC, 4 = 비트 0~3 드라이브 A~D(1 → A, 2 → B, 그 밖 → 없음), 4 면, 5 모터
                let r = p & 0x0F;
                if r < 4 {
                    self.media.fdc.write(r, v, c.now.get());
                } else if r == 4 {
                    self.media.fdc.drive = match v & 0x0F {
                        1 => 0,
                        2 => 1,
                        _ => 2,
                    };
                    self.media.fdc.side = i32::from((v >> 4) & 1);
                    self.media.fdc.motor = (v >> 5) & 1 != 0;
                }
                true
            }
        }
    }

    fn io_observe(&mut self, write: bool, port: Port, v: u8, now: Cycles) {
        self.obs.io(write, port, v, now);
    }

    #[inline(always)]
    fn io_snooping(&self) -> bool {
        // 카트리지 한 장 찾기는 싸지만, 장치가 없는 기계는 그것도 안 함
        self.ext.y8960.is_some() && self.y8960_on()
    }
    fn io_snoop_write(&mut self, c: &mut Ctx<'_, '_>, port: Port, v: u8) {
        if port.low() & 0xFE == 0x7C {
            let fmpac = self.cart_of(Mapper::FmPac).is_some();
            if let Some(y) = self.ext.y8960.as_mut() {
                y.core.fmpac = fmpac;
            }
        }
        if let Some(y) = self.ext.y8960.as_mut()
            && y.io_write(c.now, port.low(), v)
        {
            c.irq.set(IrqLine::Y8960, y.irq());
        }
    }
    fn io_snoop_read(&mut self, c: &mut Ctx<'_, '_>, port: Port) -> Option<u8> {
        let y = self.ext.y8960.as_mut()?;
        let v = y.io_read(c.now, port.low())?;
        c.irq.set(IrqLine::Y8960, y.irq());
        Some(v)
    }

    /// 9.0.23 `memdev.inc`: 읽기 사슬(Yamanooto 레지스터·SCC 창·MFR SCC+ FFFFh) · 쓰기 사슬(Lode Runner 0000~3FFF — 슬롯 상관없음,
    /// 매퍼 레지스터 `mc_hook`)
    fn mem_claims(&self, block: usize, ps: usize, ss: usize) -> Claims {
        let (rd, hook) = self.cart_in(ps, ss).and_then(|n| self.slots.carts[n].as_ref()).map_or((false, false), |c| c.claims(block));
        let lode = block < 2 && self.cart_of(Mapper::LodeRunner).is_some();
        let fdc = self.fdc_claim(block, ps, ss);
        // 9.0.23 mc_fw·mc_bun: 펌웨어 창·문절 변환 롬(A000h~BFFFh) 은 읽기·쓰기 사슬에 모두 걸림
        let fw = self.sys.fw.claims_fw(block, ps, ss) || self.sys.fw.claims_bun(block, ps, ss);
        Claims { rd: rd || fdc || fw, wr: hook || lode || fdc || fw, wr_owned: hook || fdc || fw }
    }

    fn mem_read(&mut self, c: &mut Ctx<'_, '_>, a: u16) -> Option<u8> {
        let (ps, ss) = c.mem.slot_of_page(usize::from(a >> 14));
        // 9.0.23 md_rd_order: … FW → BUN → … → FDC (펌웨어·문절 변환이 FDC 보다 먼저)
        if self.sys.fw.claims_fw(usize::from(a >> 13), ps, ss)
            && let Some(v) = self.sys.fw.read(c.mem, a)
        {
            return Some(v);
        }
        if self.sys.fw.claims_bun(usize::from(a >> 13), ps, ss)
            && let Some(v) = self.sys.fw.bun_read(c.mem, a)
        {
            return Some(v);
        }
        if self.fdc_claim(usize::from(a >> 13), ps, ss) {
            let r = self.fdc_reg(a);
            if r >= 0 {
                return self.fdc_mem_read(c.now, r);
            }
        }
        let n = self.cart_in(ps, ss)?;
        if let Some(cart) = self.slots.carts[n].as_ref()
            && cart.mapper == Mapper::Y8960
        {
            let y = self.ext.y8960.as_mut()?;
            if let Some(off) = cart.y8_scc_off(a) {
                return Some(y.scc_read(off));
            }
            if a & 0xFFE0 == 0x7FE0 && cart.y8_mio_open() {
                return y.mmio_read(c.now, a);
            }
            return None;
        }
        if let Some(cart) = self.slots.carts[n].as_ref()
            && cart.mapper == Mapper::Sfg
            && usize::from(a >> 13) == usize::from(cart.plain_base) + 1
            && a & 0x1FF8 == 0x1FF0
        {
            return Some(self.sfg_read(c, n, a & 7));
        }
        if self.slots.carts[n].as_ref()?.spc_window(usize::from(a >> 13)) {
            return Some(self.spc_read(a));
        }
        if self.slots.carts[n].as_ref()?.sunrise_ide(usize::from(a >> 13))
            && let Some(v) = self.sunrise_read(n, a)
        {
            return Some(v);
        }
        self.slots.carts[n].as_ref()?.read(a)
    }

    /// 9.0.23 쓰기 사슬: Lode Runner(받고 아래로 계속) → 매퍼 걸이(늘 "처리함")
    fn mem_write(&mut self, c: &mut Ctx<'_, '_>, a: u16, v: u8) -> bool {
        let b = usize::from(a >> 13);
        if b < 2
            && let Some(n) = self.cart_of(Mapper::LodeRunner)
        {
            self.cart_write(c, n, a, v);
        }
        let (ps, ss) = c.mem.slot_of_page(usize::from(a >> 14));
        if self.fdc_claim(b, ps, ss) {
            let r = self.fdc_reg(a);
            if r >= 0 {
                if r == 16 && self.sys.dos2.1 > 0 {
                    self.sys.dos2_bank = v & 3;
                    self.dos2_map(c.mem);
                    c.remap = true;
                }
                self.fdc_mem_write(c.now, r, v);
                return true;
            }
        }
        // 9.0.23 md_wr_order: FDC → FW → BUN → Lode Runner → 걸이 (펌웨어·문절 변환은 늘 "처리함")
        if self.sys.fw.claims_fw(b, ps, ss) {
            if self.sys.fw.write(c.mem, &self.sys.mapper, a, v) {
                c.remap = true;
            }
            return true;
        }
        if self.sys.fw.claims_bun(b, ps, ss) {
            self.sys.fw.bun_write(a, v);
            return true;
        }
        let Some(n) = self.cart_in(ps, ss) else { return false };
        if !self.slots.carts[n].as_ref().is_some_and(|x| x.claims(b).1) {
            return false;
        }
        if (a == 0x7FF4 || a == 0x7FF5) && self.slots.carts[n].as_ref().is_some_and(|x| x.mapper == Mapper::FmPac) {
            self.opll_write(u32::from(a & 1), v); // FM-PAC: 7FF4h·7FF5h = OPLL
        }
        if self.slots.carts[n].as_ref().is_some_and(|x| x.sunrise_ide(b)) && self.sunrise_write(n, a, v) {
            return true;
        }
        if let Some(cart) = self.slots.carts[n].as_ref()
            && cart.mapper == Mapper::Y8960
            && let Some(y) = self.ext.y8960.as_mut()
        {
            if (matches!(a, 0x7FE0 | 0x7FE1) || a & 0xFFF0 == 0x7FF0) && cart.y8_mio_open() {
                y.mmio_write(c.now, a, v);
                c.irq.set(IrqLine::Y8960, y.irq());
                return true;
            }
            if let Some(off) = cart.y8_scc_off(a) {
                y.scc_write(c.now, off, v);
                return true;
            }
        }
        if let Some(cart) = self.slots.carts[n].as_ref()
            && cart.mapper == Mapper::Sfg
        {
            // 롬 0x3FF0~0x3FF7 (9.0.23 cw_sfg: 카트리지 안 오프셋)
            let off = i32::from(a) - i32::from(cart.plain_base) * 8192;
            if (0x3FF0..0x3FF8).contains(&off) {
                self.sfg_write(c, n, (off & 7) as u16, v);
            }
            return true;
        }
        self.cart_write(c, n, a, v);
        true
    }

    fn frame_lines(&self) -> u32 {
        self.lines_total()
    }
    fn display_lines(&self) -> u32 {
        self.video.vdp.lines
    }
    fn line_start(&mut self, c: &mut Ctx<'_, '_>, line: u32) {
        let total = self.lines_total() as i32;
        if let Some(v9) = self.video.v9.as_mut() {
            // V9990 은 자기 프레임(PAL 313 줄)으로 셈 — MSX 줄에 비례로 나눠 돌림 (9.0.23 4.0.29·5.2.128)
            let vb = (line as i32 + 1) * self.video.v9_vt / total;
            for k in self.video.v9_vl..vb {
                v9.line_start(k, self.video.v9_vt);
            }
            c.irq.set(IrqLine::V9990, v9.irq());
        }
        // 9.0.23 줄 고리: vdp_sync → 줄 일치(FH 준비)는 0~255 줄 → line_start 시각
        for s in self.sfgs() {
            s.sync(c.now); // SFG 카트리지마다 줄마다 타이머를 맞춘다 (sync_int 는 호출 쪽이 이어서 함)
        }
        if self.ms_on() && self.ext.moon.opl4.timer_running() {
            self.ms_sync(c.now); // OPL4 타이머가 돌면 줄마다 IRQ 확인 (sync_int 는 호출 쪽이 이어서 함)
        }
        if self.makoto_on() && self.ext.makoto.timer_load_bits() != 0 {
            self.mk_sync(c.now); // Makoto 타이머가 돌면 줄마다 IRQ 확인 (sync_int 는 호출 쪽이 이어서 함)
            c.irq.set(IrqLine::Makoto, self.ext.makoto.irq());
        }
        if self.y8960_on()
            && let Some(y) = self.ext.y8960.as_mut()
        {
            y.line(c.now); // MSX-TIMER·OPL2·OPM 타이머
            c.irq.set(IrqLine::Y8960, y.irq());
        }
        if self.io.midi.needs_tick() {
            self.io.midi.tick(c.now.get()); // MSX-MIDI: 타이머 올라감·받은 바이트 (sync_int 는 호출 쪽이 이어서 함)
            c.irq.set(IrqLine::Midi, self.io.midi.irq());
        }
        let mut ticked = false;
        for s in self.sfgs().filter(|s| s.sfg_midi.needs_tick()) {
            s.sfg_midi.tick(c.now.get()); // 5.2.56 SFG MIDI 받기 (SFG 카트리지마다)
            ticked = true;
        }
        if ticked {
            c.irq.set(IrqLine::SfgMidi, self.sfg_midi_irq());
            *c.int_vec = self.sfg_int_vec();
        }
        if let Some(u) = self.mm_midi_mut() {
            u.tick(c.now.get()); // 5.2.56 Music Module MIDI 받기 (TDRE 가 돌아오는 때의 IRQ 도 줄마다 확인)
            c.irq.set(IrqLine::MmMidi, u.irq(c.now.get()));
        }
        if let Some(n) = self.cart_of(Mapper::Rs232)
            && let Some(cart) = self.slots.carts[n].as_mut()
            && cart.rs.needs_tick()
        {
            cart.rs.tick(c.now.get()); // RS-232C 카트리지: 타이머 올라감·받은 바이트 (sync_int 는 호출 쪽이 이어서 함)
            c.irq.set(IrqLine::Rs232, cart.rs.irq());
        }
        self.vdp_sync(c.now);
        if line < 256 {
            self.video.vdp.line_start();
            self.sync_vdp(c);
        }
        self.video.line_start = c.now;
        self.video.cur_line = line;
    }
    fn frame_start(&mut self, c: &mut Ctx<'_, '_>) {
        // 9.0.23 msx_run_frame 앞부분: 믹서 음량 → PSG, 이번 프레임 소리 버퍼 비움
        if let Some(o) = self.ext.net.offline.as_mut() {
            o.now += 1000 / 60;
        }
        self.sound.psg.vol_tone = self.sound.vol_psg;
        self.sound.psg.vol_click = self.sound.vol_key;
        self.sound.psg.buf_n = 0;
        self.ext.dual.psg.buf_n = 0;
        for c in self.slots.carts.iter_mut().flatten() {
            c.psg.buf_n = 0; // 카트리지 안 PSG (PSG 가 없는 카트리지는 늘 0)
        }
        self.ext.joyrex.sn.buf_n = 0;
        if let Some(y) = self.ext.y8960.as_mut() {
            y.frame_start();
        }
        self.frame_start = c.now;
        // 9.0.23 `vhd_frame` → `vhd_del_watch`: 가상 하드의 드라이브 표를 만들기 전까지 Del 을 누른 적을 매 프레임 기억.
        // 표를 만드는 한 순간(리셋 약 6 초 뒤)에만 보면 그때 떼어 있던 Del 은 놓친다
        self.media.vhd.del_watch(self.io.kbd[8] & 0x08 == 0);
        self.sound.pcm.n = 0;
        self.io.midi.frame_start(); // 지난 프레임 MIDI 는 프런트엔드가 이미 읽었음
        for s in self.sfgs() {
            s.sfg_midi.frame_start();
        }
        for a in &mut self.ext.msx_audio {
            a.mm_midi.frame_start();
        }
        self.ext.net.card.tick(c.now); // 9.0.23 msx_run_frame: netcard_tick (BUSY 해제)
        self.video.vdp.frame_start();
        self.video.v9_vt = self.video.v9.as_ref().map_or(0, V9990::frame_lines);
        self.video.v9_vl = 0;
    }
    fn vblank(&mut self, _c: &mut Ctx<'_, '_>, early_f: bool) {
        // 조기 F 였으면 VR 만 (9.0.23 4.0.129)
        if early_f {
            self.video.vdp.stat[2] |= 0x40;
        } else {
            self.video.vdp.frame_end();
        }
    }
    fn line_end(&mut self, c: &mut Ctx<'_, '_>, line: u32) {
        // 9.0.23: vdp_sync → FH(줄 끝) → sync_int → 줄 그리기 (그리기는 IRQ 비트를 안 건드림)
        self.vdp_sync(c.now);
        if line < 256 {
            self.video.vdp.line_end(line);
            self.sync_vdp(c);
        }
        if (line as usize) < VDP_H {
            self.video.vdp.render_line(line as usize);
        }
        let total = self.lines_total() as i32;
        if let Some(v9) = self.video.v9.as_mut() {
            let vb = (line as i32 + 1) * self.video.v9_vt / total;
            for k in self.video.v9_vl..vb {
                v9.line_end(k);
            }
            self.video.v9_vl = vb;
        }
    }
    fn frame_end(&mut self, c: &mut Ctx<'_, '_>) {
        // 9.0.23 msx_run_frame_inner 끝 psg_sync → msx_run_frame 의 섞기
        self.sound.psg.sync(c.now);
        if self.y8960_on()
            && let Some(y) = self.ext.y8960.as_mut()
        {
            y.render(c.now);
        }
        self.io.midi.frame_end(); // 진단: 큐를 비우기 전에 잼
        self.io.tape.frame_end();
        if let Some(f) = self.ext.fork.0 {
            f.mark(1);
        }
        self.feed_uarts(); // 섞기(= 롬 음원 판 맡기기) 앞에 — 이번 프레임에 보낸 MIDI 가 이번 판에 실리게 (2026-12-13: 한 프레임 16.7 ms 빨라짐)
        self.mix(c.now);
        if let Some(f) = self.ext.fork.0 {
            f.mark(3);
        }
    }
    fn sync_irq(&mut self, irq: &mut IrqLines, int_vec: &mut u8) {
        irq.set(IrqLine::Vdp, self.video.vdp.irq());
        irq.set(IrqLine::V9990, self.video.v9.as_ref().is_some_and(V9990::irq));
        irq.set(IrqLine::Opl4, self.ms_on() && self.ext.moon.opl4.irq()); // 3.4.4: MoonSound FM 타이머 IRQ
        irq.set(IrqLine::Makoto, self.makoto_on() && self.ext.makoto.irq()); // 8.7.28: Makoto (YM2608) 타이머 IRQ
        irq.set(IrqLine::Midi, self.io.midi.irq()); // 3.4.4: MSX-MIDI 타이머·받기 IRQ
        irq.set(IrqLine::Y8960, self.y8960_on() && self.ext.y8960.as_ref().is_some_and(|y| y.irq()));
        irq.set(IrqLine::Net, self.ext.net.card.irq_line()); // 5.0.57: 네트워크 카트리지 (IRQ 깃발·마스크)
        irq.set(IrqLine::Rs232, self.rs232().is_some_and(|r| r.irq())); // 5.2.48: RS-232C 카트리지 (8251 RxRDY·8253 타이머)
        let sfg = self.sfg_on();
        irq.set(IrqLine::Opm, sfg && self.sfg_opm_irq()); // SFG YM2151 타이머 (SFG 카트리지마다, 한 선)
        irq.set(IrqLine::SfgMidi, sfg && self.sfg_midi_irq()); // 5.2.56 SFG MIDI
        irq.set(IrqLine::MmMidi, self.mm_midi().is_some_and(Mc6850::irq_now)); // 5.2.56 Music Module MIDI
        *int_vec = if sfg { self.sfg_int_vec() } else { 0xFF }; // SFG 가 데이터 버스를 몬다(IM 2 벡터, blueMSX 와 같음)
    }
    fn vdp_f_clear(&self) -> bool {
        self.video.vdp.stat[0] & 0x80 == 0
    }
    fn dbg_vram_at(&self) -> u32 {
        self.video.vdp.addr
    }
    fn set_vdp_f(&mut self) {
        self.video.vdp.stat[0] |= 0x80;
    }
}

// ---------------------------------------------------------------- 기종 만들기

/// 기종 만들기 오류 (9.0.23 `machine_load`·`msx_setup` 의 오류)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SetupError<'p> {
    /// "missing ROM …" — 주 BIOS(슬롯 0-0, 0000h 부터) 롬이 없음
    MissingRom(&'p str),
    /// "bad ROM size …" (파일 크기 0 이거나 2 MiB 넘음) / `MSX_ERR_ROM_SIZE`(영역에 안 맞음)
    BadRomSize(&'p str),
    /// `MSX_ERR_PROFILE` — 영역 범위가 맞지 않음
    Profile,
}

impl core::fmt::Display for SetupError<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::MissingRom(n) => write!(f, "missing ROM {n}"),
            Self::BadRomSize(n) => write!(f, "bad ROM size {n}"),
            Self::Profile => f.write_str("invalid machine profile"),
        }
    }
}

/// turbo R 장치 묶음 (S1990·타이머·일시정지·PCM 포트)
#[derive(Debug, Clone, Copy, Default)]
struct TurboR {
    s1990: bool,
    timer: bool,
    pause: bool,
    pcm: bool,
    reg: u8,
    /// S1990 레지스터 6 의 값(비트 6 = ROM 모드, 비트 5 = Z80)
    cpu: u8,
    switch_at: Cycles,
    timer_base: Cycles,
    pcm_ref: Cycles,
    pcm_ctrl: u8,
}

/// 영역 하나를 어떻게 깔지
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Place {
    /// 아직 없는 영역 (빼고 켬)
    Skip,
    /// 본체 RAM 칸
    Ram,
    /// 매퍼 RAM (포트 FCh~FFh)
    MapRam,
    /// Forte II: 배선 푼 64 KiB 롬 (첫 메모리 블록)
    Forte(u16),
    /// 롬: (첫 블록, 롬 블록 수, 칸 수)
    Rom(u16, u16, u8),
    /// 기종 내장 카트리지 (9.0.23 `rg_cart`): 매퍼, 첫 블록, 버퍼 바이트, 채움 값, 내장 자리 번호
    Cart(Mapper, u16, u32, u8, usize),
    /// 기종 내장 PAC (9.0.23 `rg_pac`): SRAM 첫 블록, 내장 자리 번호
    Pac(u16, usize),
    /// 기종 내장 펌웨어 롬 (9.0.23 `rg_fw`): 첫 블록(롬 뒤에 SRAM), 롬 블록 수, SRAM 블록 수
    Fw(u16, u16, u16),
    /// 문절 변환 롬 (9.0.23 `rg_bunsetsu`): 첫 블록, 롬 블록 수 — 칸마다 롬 8 KiB 씩, 롬 끝 뒤는 FFh (반복 없음)
    Bun(u16, u16),
    /// 사전 롬 (9.0.23 `rg_jisyo`): 첫 블록, 블록 수 — 메모리 칸은 없고 BFFCh~BFFFh 로만 읽음
    Jisyo(u16, u16),
}

/// 검사를 마친 기종 (롬 데이터를 빌림). [`build`] 의 입력.
pub struct Spec<'p> {
    /// 롬이 없어 뺀 영역을 지운 설정 (9.0.23 `machine_load` 와 같음)
    pub prof: Profile<'p>,
    roms: [&'p [u8]; MAX_REGIONS],
    place: [Place; MAX_REGIONS],
    /// 없어서 뺀 롬 파일 이름 (처음 4개)
    pub missing: [&'p str; 4],
    pub n_missing: usize,
    /// 아직 만들지 못하는 영역의 형식 번호 (빼고 켬)
    pub skipped: [i32; MAX_REGIONS],
    pub n_skipped: usize,
    mapper: MapperRam,
    /// 기종 내장 디스크 롬(종류 번호, 기본 슬롯, 확장 슬롯) — 없으면 `None`
    pub disk: Option<(i32, u8, u8)>,
    /// 필요한 영역 블록 수 (카트리지 롬 빼고)
    pub blocks: usize,
    /// 옵션>화면>VDP 종류 설정 (0 자동 · 1 V9968 · 2 기종 VDP — [`resolve_vdp_kind`]). 이 라이브러리의 기본은 2(기종 그대로 — 시험·헤드리스 도구용),
    /// 껍데기가 설정 `VdpKind` 값(기본 0 자동)으로 바꾼 뒤 [`build`] 를 부른다
    pub vdp_choice: u8,
}

/// VDP 종류 설정 값: 2 = 기종 VDP ([`Spec::vdp_choice`] 의 기본)
pub const VDP_CHOICE_MACHINE: u8 = 2;

/// 기종 설정의 VDP 이름 `machine_vdp` 와 VDP 종류 설정 `choice` 로 본체 VDP 를 정한다 (마스터님 2026-12-20):
/// 0 자동 = 기종 VDP 가 TMS 계열이면 원래 TMS9918, 아니면 V9968 · 1 = 늘 V9968 (MSX1 도) · 2 = 기종 원래 VDP. 범위 밖은 자동
pub fn resolve_vdp_kind(machine_vdp: &str, choice: u8) -> VdpKind {
    let own = VdpKind::from_name(machine_vdp);
    match choice {
        1 => VdpKind::V9968,
        2 => own,
        _ if own == VdpKind::Tms9918 => own,
        _ => VdpKind::V9968,
    }
}

fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

impl<'p> Spec<'p> {
    /// 롬을 읽고(`read` = 영역 → 파일 내용, 없으면 `None`) 9.0.23 과 같은 규칙으로 검사·배치한다.
    /// `read` 는 9.0.23 처럼 파일 경로(`Region::file`, 부팅 볼륨 최상위 기준) → 기종 폴더 + 파일 이름 순서로 찾으면 된다.
    pub fn new(mut prof: Profile<'p>, mut read: impl FnMut(&crate::profile::Region<'p>) -> Option<&'p [u8]>) -> Result<Self, SetupError<'p>> {
        let mut roms: [&'p [u8]; MAX_REGIONS] = [&[]; MAX_REGIONS];
        let mut missing = [""; 4];
        let mut n_missing = 0;
        // 9.0.23 machine_load: 롬 읽기, 없으면 (주 BIOS 가 아니면) 그 영역을 빼고 켬
        let mut i = 0;
        while i < prof.n_regions {
            let r = prof.regions[i];
            let needs = !matches!(r.kind, RegionType::Ram | RegionType::RamMapper | RegionType::Pac)
                && !(matches!(r.kind, RegionType::Cart | RegionType::Y8960) && r.file.is_empty());
            if !needs {
                i += 1;
                continue;
            }
            match read(&r) {
                Some(d) => {
                    // 9.0.23 machine.c:118 — 펌웨어 영역(큰 펌웨어 롬 자리에 읽음)에는 MSX_ROM_MAX 상한을 걸지 않는다
                    if d.is_empty() || (r.kind != RegionType::Fw && d.len() > ROM_MAX) {
                        return Err(SetupError::BadRomSize(r.file));
                    }
                    roms[i] = d;
                    i += 1;
                }
                None => {
                    if r.slot == 0 && r.sub == 0 && r.start == 0 && r.kind != RegionType::Kanji {
                        return Err(SetupError::MissingRom(r.file));
                    }
                    if n_missing < 4 {
                        missing[n_missing] = basename(r.file);
                        n_missing += 1;
                    }
                    // 내장 Y8960 은 확장 BASIC 롬이 없어도 칩은 있음
                    if r.kind == RegionType::Y8960 {
                        i += 1;
                        continue;
                    }
                    prof.regions.copy_within(i + 1..prof.n_regions, i);
                    roms.copy_within(i + 1..prof.n_regions, i);
                    prof.n_regions -= 1;
                }
            }
        }
        // 9.0.23 msx_setup: 영역 검사 + 영역 종류마다 (regions.inc)
        let mut place = [Place::Skip; MAX_REGIONS];
        let mut skipped = [0; MAX_REGIONS];
        let mut n_skipped = 0;
        let mut mapper = MapperRam::default();
        let ram_first = FIRST_FREE_BLOCK;
        let mut next = ram_first + 8;
        let mut rom_regions = [(0usize, 0u16); MAX_REGIONS]; // (영역, 블록 수) — 매퍼 RAM 뒤에 놓으려고 나중에 번호를 줌
        let mut n_rom = 0;
        let mut n_int = 0; // 내장 카트리지 자리 (9.0.23 int_cart_alloc)
        let mut disk = None;
        for (i, r) in prof.regions().iter().enumerate() {
            if !matches!(r.kind, RegionType::Kanji | RegionType::Jisyo | RegionType::RomDos2)
                && (r.slot > 3 || r.sub > 3 || r.count < 1 || r.start + r.count > 8)
            {
                return Err(SetupError::Profile);
            }
            match r.kind {
                RegionType::Ram => place[i] = Place::Ram,
                RegionType::RamMapper => {
                    // 9.0.23 rg_mapram: 2의 거듭제곱 조각 수로 (16 KiB 이상)
                    let sz = u32::from(r.size_blocks) * 8192;
                    let mut p2 = 16384u32;
                    while p2 * 2 <= sz && p2 * 2 <= MRAM_MAX {
                        p2 *= 2;
                    }
                    mapper = MapperRam { size: p2, ps: usize::from(r.slot), ss: usize::from(r.sub), first: 0, reg: [3, 2, 1, 0] };
                    place[i] = Place::MapRam;
                }
                RegionType::RomNormal | RegionType::RomBasic => {
                    // 9.0.23 rg_rom: 파일이 칸보다 크면(8 KiB 배수, 슬롯 끝 안) 파일 크기만큼 깔기
                    let img = roms[i];
                    let mut region_size = usize::from(r.count) * 8192;
                    let mut nblk = r.count;
                    if img.len() > region_size && img.len().is_multiple_of(8192) && usize::from(r.start) * 8192 + img.len() <= 65536 {
                        region_size = img.len();
                        nblk = (img.len() / 8192) as u8;
                    }
                    if img.len() > region_size || !img.len().is_multiple_of(8192) {
                        return Err(SetupError::BadRomSize(r.file));
                    }
                    let b = (img.len() / 8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Rom(0, b, nblk);
                }
                RegionType::Forte if r.slot <= 3 && r.sub <= 3 => {
                    // 9.0.23 rg_forte: 롬 칩의 주소선·자료선 배선을 풀어 64 KiB 로 (파일 앞 64 KiB 까지만 씀)
                    rom_regions[n_rom] = (i, 8);
                    n_rom += 1;
                    place[i] = Place::Forte(0);
                }
                RegionType::Kanji => {
                    // 9.0.23 rg_kanji: 메모리 블록에 슬롯 칸은 없고(nblk 0) 포트 D8h~DBh 로만 읽는다
                    let b = roms[i].len().div_ceil(8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Rom(0, b, 0);
                }
                RegionType::RomDos2 if roms[i].len() >= 16384 && roms[i].len().is_multiple_of(16384) && r.slot <= 3 && r.sub <= 3 => {
                    // 9.0.23 rg_dos2: MSX-DOS2 롬은 4000h~7FFFh 에 뱅크 0(첫 16 KiB)만 연결 (뱅크 레지스터는 turbo R 디스크 롬 쪽에만 있음)
                    let b = (roms[i].len() / 8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Rom(0, b, 2);
                }
                RegionType::DiskRom if r.blue == 143 && roms[i].len() > 16384&& roms[i].len().is_multiple_of(16384) => {
                    // 9.0.23 rg_disk: turbo R 의 DOS 2.3 뱅크 롬 — 4000h~7FFFh 에 16 KiB 뱅크, 7FF0h 쓰기로 뱅크(0~3)를 고름
                    let b = (roms[i].len() / 8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Rom(0, b, 2);
                    disk = Some((r.blue, r.slot, r.sub));
                }
                RegionType::DiskRom if matches!(r.blue, 57 | 63 | 64 | 65 | 67 | 143) => {
                    // 9.0.23 rg_disk(+5.3.59): 롬 부분은 일반 롬. 롬(8 KiB 배수)이 칸보다 작으면 거울로 반복하지 않고 롬 크기만큼만 깐다.
                    // (turbo R 의 16 KiB 넘는 DOS 2.3 뱅크 롬은 아직 — 아래 `_` 로 빠짐. Microsol(63)은 메모리가 아니라 I/O 포트 D0h~ 로 FDC 를 쓴다)
                    let img = roms[i];
                    let mut nblk = r.count;
                    if !img.is_empty() && img.len().is_multiple_of(8192) && img.len() < usize::from(r.count) * 8192 {
                        nblk = (img.len() / 8192) as u8;
                    }
                    let mut region_size = usize::from(nblk) * 8192;
                    if img.len() > region_size && img.len().is_multiple_of(8192) && usize::from(r.start) * 8192 + img.len() <= 65536 {
                        region_size = img.len();
                        nblk = (img.len() / 8192) as u8;
                    }
                    if img.len() > region_size || !img.len().is_multiple_of(8192) {
                        return Err(SetupError::BadRomSize(r.file));
                    }
                    let b = (img.len() / 8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Rom(0, b, nblk);
                    disk = Some((r.blue, r.slot, r.sub));
                }
                RegionType::Sunrise if n_int < INT_CARTS && !roms[i].is_empty() && r.slot <= 3 && r.sub <= 3 => {
                    // 9.0.23 rg_sunrise: 기종 내장 Sunrise IDE = 내장 카트리지 자리 (롬이 있어야)
                    let size = roms[i].len();
                    let b = (size.div_ceil(8192) + Cart::extra_blocks(Mapper::Sunrise)) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Cart(Mapper::Sunrise, 0, size as u32, 0xFF, n_int);
                    n_int += 1;
                }
                RegionType::Pac if n_int < INT_CARTS => {
                    rom_regions[n_rom] = (i, 4);
                    n_rom += 1;
                    place[i] = Place::Pac(0, n_int);
                    n_int += 1;
                }
                RegionType::Pac => {}
                RegionType::Fw => {
                    // 9.0.23 rg_fw: turbo R 내장 소프트웨어(27·68)는 켰을 때만 (끄면 영역을 그냥 뺌 — 알림 없음)
                    if !prof.fw_turbor && matches!(r.blue, 27 | 68) {
                        continue;
                    }
                    let rb = roms[i].len().div_ceil(8192) as u16;
                    let sb = Fw::sram_blocks_for(r.blue);
                    rom_regions[n_rom] = (i, rb + sb);
                    n_rom += 1;
                    place[i] = Place::Fw(0, rb, sb);
                }
                RegionType::Bunsetsu => {
                    let b = roms[i].len().div_ceil(8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Bun(0, b);
                }
                RegionType::Jisyo => {
                    let b = roms[i].len().div_ceil(8192) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Jisyo(0, b);
                }
                RegionType::Y8960 if n_int < INT_CARTS && r.slot <= 3 && r.sub <= 3 && !place.iter().any(|p| matches!(p, Place::Cart(Mapper::Y8960, ..))) => {
                    // 내장 Y8960 (한 장) = 내장 카트리지 자리, 버퍼는 카트리지와 같은 SRAM 256 KiB
                    let size = crate::y8960::SRAM_SIZE;
                    let b = (size.div_ceil(8192) + Cart::extra_blocks(Mapper::Y8960)) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Cart(Mapper::Y8960, 0, size as u32, 0, n_int);
                    n_int += 1;
                }
                RegionType::Cart => {
                    // 9.0.23 rg_cart: 쓸 수 있는 매퍼(또는 파일 없음)는 버퍼(cart_size, 채움 값)에 파일을 옮김
                    use Mapper::*;
                    let Some(mp) = Mapper::from_number(u32::from(r.cart_mapper)).filter(|m| m.supported()) else {
                        skipped[n_skipped] = r.blue;
                        n_skipped += 1;
                        continue;
                    };
                    let img = roms[i];
                    let writable = matches!(mp, MfrScc | MfrSccP | EseScc | MegaScsi | WaveScsi | MatraInk | EseRam | MegaRam | Ram | SccPlus | Gide) || img.is_empty();
                    let size = if writable { if r.cart_size != 0 { r.cart_size as usize } else { img.len() } } else { img.len() };
                    if n_int >= INT_CARTS || size == 0 || !cart::size_ok(mp, size) {
                        continue;
                    }
                    let b = (size.div_ceil(8192) + Cart::extra_blocks(mp)) as u16;
                    rom_regions[n_rom] = (i, b);
                    n_rom += 1;
                    place[i] = Place::Cart(mp, 0, size as u32, if writable { r.cart_fill } else { 0xFF }, n_int);
                    n_int += 1;
                }
                _ => {
                    skipped[n_skipped] = r.blue;
                    n_skipped += 1;
                }
            }
        }
        if mapper.size != 0 {
            mapper.first = next;
            next += (mapper.size / 8192) as u16;
        }
        for &(i, b) in &rom_regions[..n_rom] {
            place[i] = match place[i] {
                Place::Rom(_, _, nblk) => Place::Rom(next, b, nblk),
                Place::Forte(_) => Place::Forte(next),
                Place::Cart(mp, _, size, fill, k) => Place::Cart(mp, next, size, fill, k),
                Place::Pac(_, k) => Place::Pac(next, k),
                Place::Fw(_, rb, sb) => Place::Fw(next, rb, sb),
                Place::Bun(_, nb) => Place::Bun(next, nb),
                Place::Jisyo(_, nb) => Place::Jisyo(next, nb),
                p => p,
            };
            next += b;
        }
        Ok(Self { prof, roms, place, missing, n_missing, skipped, n_skipped, mapper, disk, blocks: usize::from(next), vdp_choice: VDP_CHOICE_MACHINE })
    }

    /// 없어서 뺀 롬 이름
    pub fn missing(&self) -> &[&'p str] {
        &self.missing[..self.n_missing]
    }
    /// 아직 만들지 못해 뺀 영역의 형식 번호
    pub fn skipped(&self) -> &[i32] {
        &self.skipped[..self.n_skipped]
    }
    /// 이 기종 + 카트리지 롬 `cart_bytes` 바이트(슬롯 모두 합)에 필요한 영역 크기 (바이트) — 메모리 블록 + 끝에 VDP 큰 버퍼
    pub fn arena_bytes(&self, cart_bytes: usize) -> usize {
        (self.blocks + cart_bytes.div_ceil(8192)) * BLOCK + crate::vdp::MEM_BYTES + self.vdp_x_bytes()
    }

    /// 본체 VDP 종류 — 기종 VDP 이름과 VDP 종류 설정(`vdp_choice`)으로 정해진다 ([`resolve_vdp_kind`])
    pub fn vdp_kind(&self) -> VdpKind {
        resolve_vdp_kind(self.prof.vdp, self.vdp_choice)
    }

    /// VDP 가 V9968 로 정해지면 위쪽 VRAM 128 KiB (끝의 VDP 큰 버퍼 바로 앞), 아니면 0 — MSX1·기종 VDP 선택에서는 잡지 않는다
    fn vdp_x_bytes(&self) -> usize {
        if self.vdp_kind() == VdpKind::V9968 { crate::vdp::VRAM } else { 0 }
    }
}

/// 9.0.23 `msx_exp_layout`(확장기 기본값 = 기종 그대로)의 카트리지 슬롯 0·1 자리.
/// 카트리지 연결부(External Slots)가 있는 기본 슬롯을 **번호 순서로** 둘 고르고, 기종이 이미 나눈 슬롯이면 서브슬롯 0~3 을 차례로 쓴다.
pub fn cart_layout(prof: &Profile<'_>) -> [Option<(usize, usize)>; CART_SLOTS] {
    let mut has = [false; 4];
    for &es in &prof.ext_slot {
        if (0..=3).contains(&es) {
            has[es as usize] = true;
        }
    }
    let units: [Option<usize>; 2] = {
        let mut u = [None; 2];
        let mut k = 0;
        for (ps, &h) in has.iter().enumerate() {
            if h && k < 2 {
                u[k] = Some(ps);
                k += 1;
            }
        }
        u
    };
    let sub = |ps: usize| prof.subslotted[ps] != 0;
    let mut out = [None; CART_SLOTS];
    // 직접 고른 기종: 카트리지 1 = A, 2 = B, 그 뒤 C~E — 적힌 자리 하나씩 (겹치면 뒤의 것은 비움)
    if prof.cart_exact && !prof.cart_expanded {
        let mut idx = 0;
        for (n, &es) in prof.ext_slot.iter().enumerate() {
            let at = (0..=3).contains(&es).then(|| (es as usize, if sub(es as usize) { (prof.ext_ss[n] & 3) as usize } else { 0 }));
            let at = at.filter(|v| !out.contains(&Some(*v)));
            // A·B 는 번호를 지킴(없으면 빈 번호), C~E 는 있는 것만 이어서
            if n < 2 || at.is_some() {
                out[idx] = at;
                idx += 1;
            }
        }
        return out;
    }
    let mut idx = 0;
    let mut push = |v: (usize, usize)| {
        if idx < CART_SLOTS {
            out[idx] = Some(v);
        }
        idx += 1;
    };
    for u in units.into_iter().flatten() {
        if sub(u) {
            for ss in 0..4 {
                push((u, ss));
            }
        } else {
            push((u, 0));
        }
    }
    for (n, &es) in prof.ext_slot.iter().enumerate() {
        if !(0..=3).contains(&es) || units.contains(&Some(es as usize)) {
            continue;
        }
        let es = es as usize;
        push((es, if sub(es) { (prof.ext_ss[n] & 3) as usize } else { 0 }));
    }
    out
}

/// 지금 카트리지 슬롯 둘의 실제 확장 상태 (9.0.23 `M->expand` = 적용된 eff 값 — 사용자가 바꾼 차이가 아님, msx.c:623):
/// 비트 0 = 첫째 카트리지 슬롯, 비트 1 = 둘째 카트리지 슬롯이 서브슬롯으로 나뉘어 있음. [`expand_prof`] 를 적용한 뒤의 `prof` 로 부를 것
pub fn expand_state(prof: &Profile<'_>) -> u8 {
    let mut has = [false; 4];
    for &es in &prof.ext_slot {
        if (0..=3).contains(&es) {
            has[es as usize] = true;
        }
    }
    let mut eff = 0u8;
    let mut k = 0;
    for (ps, &h) in has.iter().enumerate() {
        if h && k < 2 {
            if prof.subslotted[ps] != 0 {
                eff |= 1 << k;
            }
            k += 1;
        }
    }
    eff
}

/// 카트리지 슬롯 둘(연결부가 있는 기본 슬롯)의 확장 (9.0.23 `msx_exp_units`·`msx_exp_default`·`msx_exp_layout`·`msx_set_expand`):
/// 카트리지 슬롯을 서브슬롯 넷으로 나누면 카트리지가 둘 → 최대 여덟 (1-0~1-3 + 2-0~2-3). `delta` 비트 0 = 첫째 슬롯, 비트 1 = 둘째 슬롯이 기종 기본값과 **반대**가 된다.
/// 부팅 때 [`Spec`] 을 만든 뒤 [`build`] 전에 `spec.prof` 에 적용한다 (슬롯 나눔이 칸 표에 반영됨). 불가능하면 `Err(())`: 연결부가 없는 슬롯을 바꾸거나,
/// 기종이 이미 나눈 슬롯(안에 영역이 있음)을 합치려는 때
pub fn expand_prof(prof: &mut Profile<'_>, delta: u8) -> Result<(), &'static str> {
    let mut has = [false; 4];
    for &es in &prof.ext_slot {
        if (0..=3).contains(&es) {
            has[es as usize] = true;
        }
    }
    let mut u = [-1i32; 2];
    let mut nu = 0;
    for (ps, &h) in has.iter().enumerate() {
        if h && nu < 2 {
            u[nu] = ps as i32;
            nu += 1;
        }
    }
    let mut def = 0u8;
    for (k, &uk) in u.iter().enumerate() {
        if uk >= 0 && prof.subslotted[uk as usize] != 0 {
            def |= 1 << k;
        }
    }
    let eff = def ^ delta;
    if eff > 3 || (nu < 2 && eff & 2 != 0) || (nu < 1 && eff != 0) {
        return Err("this machine has no such cartridge slot to expand");
    }
    for (k, &uk) in u.iter().enumerate() {
        if uk >= 0 && (eff >> k) & 1 == 0 && def >> k & 1 != 0 && prof.regions[..prof.n_regions].iter().any(|r| i32::from(r.slot) == uk) {
            return Err("slot already expanded by the machine"); // 기종이 이미 나눈 슬롯은 합칠 수 없음
        }
    }
    for (k, &uk) in u.iter().enumerate() {
        if uk >= 0 {
            prof.subslotted[uk as usize] = i32::from((eff >> k) & 1);
        }
    }
    prof.cart_expanded = eff != def;
    Ok(())
}

/// 속성 창에서 고른 슬롯 확장 값 `want`(delta)를 받을 수 있는 값으로 고친다 (9.0.23 `set_expand`, fe.c:7966-7973): 없는 카트리지 슬롯의 비트는 끄고,
/// 기종 내장 장치가 들어 있는 슬롯(기종이 이미 나눈 슬롯 — 합치려면 delta 비트 = 1)은 끌 수 없어 그 비트를 끈다. 돌려주는 둘째 값은 그런 슬롯이 있었는가(알림용)
pub fn expand_clamp(prof: &Profile<'_>, native: [i32; 4], want: u8) -> (u8, bool) {
    let mut has = [false; 4];
    for &es in &prof.ext_slot {
        if (0..=3).contains(&es) {
            has[es as usize] = true;
        }
    }
    let mut out = want & 3;
    let mut locked_hit = false;
    let mut k = 0;
    for (ps, &h) in has.iter().enumerate() {
        if !h || k >= 2 {
            continue;
        }
        if native[ps] != 0 && prof.regions[..prof.n_regions].iter().any(|r| usize::from(r.slot) == ps) && out >> k & 1 != 0 {
            out &= !(1 << k);
            locked_hit = true;
        }
        k += 1;
    }
    for j in k..2 {
        out &= !(1 << j); // 없는 카트리지 슬롯
    }
    (out, locked_hit)
}

/// 실행 중에 슬롯 확장을 바꾼다 (9.0.23 `msx_set_expand` = `exp_apply` + 카트리지 칸 다시 맞춤). `delta` 는 [`expand_prof`] 와 같고,
/// `native` 는 기종이 원래 나눈 슬롯(`Profile::subslotted` 를 처음 읽었을 때 값 — 이미 바꾼 `prof` 에서는 기본값을 다시 셀 수 없어서).
/// 꽂힌 카트리지는 모두 뺀다(9.0.23 `expand_apply` 가 먼저 빼는 것과 같음 — 셸은 SRAM 저장·특수 카트리지 정리를 그 앞에서). 불가능하면 아무것도 안 바꾸고 `Err`.
/// 슬롯 레지스터는 부르는 쪽이 [`reset`] 으로 되돌린다.
pub fn set_expand<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, prof: &mut Profile<'_>, native: [i32; 4], delta: u8) -> Result<(), &'static str> {
    let cur = prof.subslotted;
    prof.subslotted = native;
    if let Err(e) = expand_prof(prof, delta) {
        prof.subslotted = cur;
        return Err(e);
    }
    for n in 0..CART_SLOTS {
        eject_cart(m, n);
    }
    for ps in 0..4 {
        m.mem.subslotted[ps] = prof.subslotted[ps] != 0;
    }
    m.dev.slots.cart_at = cart_layout(prof);
    let sub = m.mem.subslotted;
    m.dev.sys.fw.resubslot(sub);
    if m.dev.media.fdc_builtin {
        m.dev.media.fdc_subslotted = sub[m.dev.media.fdc_ps & 3];
    }
    m.io.invalidate();
    m.remap();
    Ok(())
}

/// 기종을 영역 메모리에 깔고 켠다 (9.0.23 `msx_setup` + `msx_reset`). `arena` 는 [`Spec::arena_bytes`] 이상 (8 KiB 배수):
/// 앞쪽 = 메모리 블록(RAM·롬·카트리지), 끝 [`crate::vdp::MEM_BYTES`] = VDP 큰 버퍼.
pub fn build<'a, O: IoObserver>(spec: &Spec<'_>, arena: &'a mut [u8], obs: O) -> Machine<'a, Msx<'a, O>> {
    let split = arena.len() - crate::vdp::MEM_BYTES;
    let (rest, vdp_mem) = arena.split_at_mut(split);
    let xb = spec.vdp_x_bytes();
    let (blocks, vdp_x) = rest.split_at_mut(rest.len() - xb);
    let mut mem = MemoryMap::new(blocks);
    let prof = &spec.prof;
    for ps in 0..4 {
        mem.subslotted[ps] = prof.subslotted[ps] != 0;
    }
    let mut dev = Msx::new(obs, spec.vdp_kind(), vdp_mem);
    dev.video.vdp_base = VdpKind::from_name(prof.vdp); // 기종 원래 VDP (상태 불러오기가 V9968 을 벗을 때 돌아갈 종류)
    if xb != 0 {
        vdp_x.fill(0);
        dev.video.vdp.vram_x = vdp_x;
    }
    dev.sys.ram_first = FIRST_FREE_BLOCK;
    for (i, r) in prof.regions().iter().enumerate() {
        let st = if r.kind == RegionType::RomDos2 { 2 } else { usize::from(r.start) };
        let (s, q) = (usize::from(r.slot), usize::from(r.sub));
        match spec.place[i] {
            Place::Skip | Place::MapRam => {}
            Place::Ram => {
                for b in st..st + usize::from(r.count) {
                    mem.slot_rd[s][q][b] = dev.sys.ram_first + b as u16;
                    mem.slot_wr[s][q][b] = dev.sys.ram_first + b as u16;
                }
            }
            Place::Rom(first, nb, nblk) => {
                let img = spec.roms[i];
                load(&mut mem, first, nb, img);
                // 영역보다 작은 롬은 반복 배치 (9.0.23 rg_rom)
                for k in 0..usize::from(nblk) {
                    mem.slot_rd[s][q][st + k] = first + (k as u16 % nb);
                }
                if r.kind == RegionType::Kanji {
                    dev.io.kanji = (first, img.len() as u32);
                    let kl = prof.key_layout.as_bytes();
                    // 한글 기종(KeyLayout=korean)의 256 KiB 폰트 롬은 D9 행 주소를 7비트로 받음 (9.0.23 4.x, openMSX hangul 형식)
                    let korean = kl.len() >= 3 && kl[..3].eq_ignore_ascii_case(b"kor");
                    dev.io.kanji_hi_mask = if img.len() == 0x40000 && korean { 0x7F } else { 0x3F };
                }
                if r.kind == RegionType::DiskRom && r.blue == 143 && img.len() > 16384 && img.len().is_multiple_of(16384) {
                    dev.sys.dos2 = (first, nb);
                }
                // 8 KiB 롬이 16 KiB 칸 앞쪽에 혼자면 뒤쪽에도 거울
                if nblk == 1 && img.len() == 8192 && st & 1 == 0 && st < 7 && mem.slot_rd[s][q][st + 1] == crate::mem::FF_BLOCK {
                    mem.slot_rd[s][q][st + 1] = first;
                }
            }
            Place::Forte(first) => {
                let img = spec.roms[i];
                let buf = mem.region_mut(first, 8);
                buf.fill(0xFF);
                for (a, &d) in img.iter().enumerate().take(65536) {
                    let (v, d) = (a as u32, u32::from(d));
                    let bit = |x: u32, n: u32| (x >> n) & 1;
                    let ca = bit(v, 10) | ((v & 0xFF) << 1) | (bit(v, 12) << 9) | (bit(v, 15) << 10) | (bit(v, 14) << 11) | (bit(v, 13) << 12) | (bit(v, 8) << 13) | (bit(v, 9) << 14) | (bit(v, 11) << 15);
                    let cd = bit(d, 1) | (bit(d, 2) << 1) | (bit(d, 4) << 2) | (bit(d, 0) << 3) | (bit(d, 7) << 4) | (bit(d, 6) << 5) | (bit(d, 5) << 6) | (bit(d, 3) << 7);
                    buf[ca as usize] = cd as u8;
                }
                for k in 0..usize::from(r.count).min(8usize.saturating_sub(st)) {
                    mem.slot_rd[s][q][st + k] = first + (k as u16 & 7);
                }
            }
            Place::Cart(mp, first, size, fill, k) => {
                // 9.0.23 rg_cart: 버퍼를 채움 값으로 → 파일 내용 (쓸 수 없는 매퍼는 파일 그대로)
                let size = size as usize;
                let nb = size.div_ceil(8192);
                let buf = mem.region_mut(first, nb);
                buf.fill(0xFF);
                buf[..size].fill(fill);
                let img = spec.roms[i];
                let mut l = img.len().min(size);
                if mp == Mapper::Y8960 {
                    // [`insert_y8960`] 과 같은 배치: 앞 128 KiB = FFh + 확장 BASIC 롬, 뒤 128 KiB = 0
                    buf[..crate::y8960::BIOS_SIZE].fill(0xFF);
                    l = img.len().min(crate::y8960::BIOS_SIZE);
                }
                buf[..l].copy_from_slice(&img[..l]);
                let mut c = Cart::new(mp, &mut mem, first, size, s, q);
                c.internal = true;
                dev.slots.carts[CART_SLOTS + k] = Some(c);
            }
            Place::Pac(sram, k) => dev.slots.carts[CART_SLOTS + k] = Some(Cart::internal_pac(&mut mem, sram, s, q)),
            Place::Fw(first, rb, sb) => {
                // 롬 블록 뒤에 SRAM 블록 (처음 FFh, openMSX 와 같음). 슬롯 표는 reset 의 `Fw::reset` 이 놓는다.
                let img = spec.roms[i];
                load(&mut mem, first, rb, img);
                mem.region_mut(first + rb, usize::from(sb)).fill(0xFF);
                dev.sys.fw.setup(r.blue, r.slot, r.sub, prof.subslotted[s] != 0, r.start, r.count, first, img.len() as u32, first + rb);
            }
            Place::Bun(first, nb) => {
                let img = spec.roms[i];
                load(&mut mem, first, nb, img);
                for k in 0..usize::from(r.count) {
                    mem.slot_rd[s][q][st + k] = if k < usize::from(nb) { first + k as u16 } else { crate::mem::FF_BLOCK };
                }
                dev.sys.fw.setup_bunsetsu(r.slot, r.sub, prof.subslotted[s] != 0);
            }
            Place::Jisyo(first, nb) => {
                let img = spec.roms[i];
                load(&mut mem, first, nb, img);
                dev.sys.fw.setup_jisyo(first, img.len() as u32);
            }
        }
    }
    dev.update_ide_compat();
    dev.update_sfg(Cycles::ZERO);
    dev.update_net();
    dev.ext.music.opll_dev = prof.opll;
    dev.ext.msx_audio[0].opl_dev = prof.y8950; // 기종 내장 = 슬롯 없는 자리 0 (C0h·C1h)
    dev.ext.moon.moon_dev = prof.moonsound;
    dev.ext.joyrex.on = prof.joyrex;
    dev.io.midi.on = prof.midi;
    dev.io.midi.hw = prof.midi_hw;
    dev.sys.fw_switch = prof.fw_turbor;
    dev.io.tr = TurboR { s1990: prof.s1990, timer: prof.trtimer, pause: prof.trpause, pcm: prof.pcm, cpu: 0x60, ..TurboR::default() };
    dev.sys.mapper = spec.mapper;
    if let Some((kind, slot, sub)) = spec.disk {
        dev.media.fdc_kind = kind;
        dev.media.fdc_ps = usize::from(slot);
        dev.media.fdc_ss = usize::from(sub);
        dev.media.fdc_subslotted = prof.subslotted[usize::from(slot)] != 0;
        dev.media.fdc_builtin = true;
    }
    dev.media.fdc.ndrives = if prof.fdc_count == 1 { 1 } else { 2 }; // [FDC] Count
    dev.io.rtc.on = prof.v99x8() || prof.cmos != 0;
    dev.io.s1985 = prof.s1985;
    dev.io.f4 = prof.f4;
    dev.io.av = prof.av;
    dev.sys.mat_on = prof.matsushita != 0;
    dev.slots.cart_at = cart_layout(prof);
    dev.sys.free_block = spec.blocks as u16;
    let mut m = Machine::new(Z80::new(), mem, dev);
    reset(&mut m);
    m
}

/// 기계를 켠 상태로 (9.0.23 `msx_reset` = RAM·매퍼 RAM 지움 + `reset_common`):
/// CPU 리셋(시각은 그대로) + `halt_ei`, M1 대기 1, 장치 리셋, 매퍼 레지스터 3·2·1·0, 기본 슬롯 0·확장 0, 칸 다시.
pub fn reset<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    m.dev.power_ons = m.dev.power_ons.wrapping_add(1);
    reset_ex(m, true);
}

/// 소프트 리셋 (9.0.23 `msx_soft_reset` = `reset_common` + `midi_id_patch`): [`reset`] 에서 RAM·매퍼 RAM 을 지우는 일과
/// 하드 리셋에서만 하는 장치 정리(MIDI·네트워크 카드·X86 Multimedia 재생기)를 뺀 것. 실행 중이던 프로그램의 RAM 은 그대로 남는다.
pub fn soft_reset<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    reset_ex(m, false);
}

fn reset_ex<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, hard: bool) {
    if hard {
        for b in 0..8 {
            m.mem.block_mut(m.dev.sys.ram_first + b).fill(0);
        }
        let mr = m.dev.sys.mapper;
        for b in 0..(mr.size / 8192) as u16 {
            m.mem.block_mut(mr.first + b).fill(0);
        }
    }
    m.dev.media.chput_n = 0;
    let now = m.cpu.cycles;
    for s in m.dev.sfgs() {
        s.machine_reset(now); // 9.0.23 msx_reset: opm_reset, opm_t = cycles, sfg_vec = FFh (SFG 카트리지마다)
    }
    m.dev.io.tr.reg = 0;
    m.dev.io.tr.cpu = 0x60; // Z80, ROM 모드로 시작
    m.dev.io.tr.timer_base = m.cpu.cycles;
    m.dev.io.tr.pcm_ctrl = 0;
    m.cpu.r8_delay = [0; 4];
    m.dev.sys.dos2_bank = 0; // 9.0.23 msx_reset: dos2_bank = 0 → dos2_map
    m.dev.dos2_map(&mut m.mem);
    m.cpu.reset();
    m.cpu.r800 = false;
    m.cpu.halt_ei = true;
    m.cpu.m1_wait = 1;
    m.cpu.vdp_wait = u8::from(m.dev.io.tr.s1990);
    let now = m.cpu.cycles;
    m.dev.reset_ex(now, hard);
    m.dev.sys.mapper.map(&mut m.mem);
    m.mem.primary = 0;
    m.mem.subslot = [0; 4];
    m.frame = 0;
    m.line_budget = 0;
    for c in m.dev.slots.carts.iter().flatten() {
        c.reset_ram(&mut m.mem); // 네트워크 카트리지: 6000~7FFF RAM 사본을 롬으로 (9.0.23 cart_reset)
        c.map(&mut m.mem);
    }
    m.dev.sys.fw.reset(&mut m.mem, &m.dev.sys.mapper); // 9.0.23 msx_reset: fw_reset (뱅크·제어·주소 0, 표 다시) — SRAM 내용은 그대로
    m.remap();
    net_reapply(m); // 위에서 모든 카트리지를 다시 이었으므로, 안 쓰는 네트워크 카트리지는 다시 숨김 (둘 다 보이면 Nextor 부팅이 멈춤)
    midi_id_patch(m);
}

/// 호스트가 받은 자료·망 상태 변화를 알린다 (9.0.23 `msx_net_event`): 네트워크 카드의 IRQ 깃발을 올리고 인터럽트 선을 맞춘다
pub fn net_event<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    m.dev.net_event();
    m.sync_int();
}

/// 3.6.1 `midi_id_patch`: MSX-MIDI 가 든 기종(GT)에서 내장 MIDI 를 끄면 BIOS 002Eh 비트 0(MSX-MIDI 있음)도 지움.
/// 리셋 직후 페이지 0 = 슬롯 0-0 메인 롬.
fn midi_id_patch<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    if !m.dev.io.midi.hw {
        return;
    }
    let blk = m.mem.slot_rd[0][0][0];
    if blk <= DISCARD_BLOCK {
        return;
    }
    let on = m.dev.io.midi.on;
    let b = &mut m.mem.block_mut(blk)[0x2E];
    *b = if on { *b | 1 } else { *b & !1 };
}

/// MSX-MIDI 를 켜거나 끈다 (9.0.23 `msx_set_midi` — 프런트엔드의 "내장 MIDI" 설정·외장 MSX-MIDI). I/O 사슬 다시.
/// 기계 리셋은 안 함: BIOS ID(002Eh 비트 0, 기종에 MSX-MIDI 가 있을 때만)는 다음 리셋에 맞춰진다.
pub fn set_midi<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.io.midi.on = on;
    m.io.invalidate();
    m.sync_int(); // 꺼지면 IRQ 선도 내림
}

/// 슬롯 없는 MSX-AUDIO(자리 0, 포트 C0h·C1h — 기종 내장과 같은 자리)를 켜거나 끈다 (9.0.23 `msx_audio_enable` — 칩 메모리는 `m.dev.ext.msx_audio[0].opl` 에
/// 미리 꽂아 둘 것, 켤 때 칩 리셋). 카트리지로 꽂는 MSX-AUDIO 는 [`attach_audio`]. I/O 사슬 다시. 기계 리셋은 안 함.
pub fn enable_audio<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.ext.msx_audio[0].enable(on, None, 1);
    m.io.invalidate();
}

/// 슬롯 `n` 에 꽂을 MSX-AUDIO 카트리지가 받을 자리 (꺼진 첫 자리, 또는 지금 그 슬롯이 가진 자리 — 꽂으면 옛것은 빠지므로). 둘 다 쓰는 중이면 `None`
/// (실기도 MSX-AUDIO 는 마스터·슬레이브 두 대까지)
pub fn audio_seat_for<O: IoObserver>(m: &Msx<'_, O>, n: usize) -> Option<usize> {
    m.ext.msx_audio.iter().position(|a| !a.opl_dev || a.by_sw || a.slot == Some(n as u8))
}

/// MSX-AUDIO 카트리지(이미 슬롯 `n` 에 꽂은 일반 롬·FS-CA1 매퍼)에 칩을 잇는다 (9.0.23 `audio_insert`·`audiorom_insert`·`ca1_insert` 의 `msx_audio_enable`):
/// [`audio_seat_for`] 의 자리를 켜고(칩 리셋) 포트는 자리 0 = C0h·C1h(마스터)·자리 1 = C2h·C3h(슬레이브) — FS-CA1 은 그 카트리지의 7FFFh 가 고름.
/// `midi` = Music Module(NMS-1205)의 MC6850 MIDI UART 도 켬. 그 카트리지를 뽑으면([`eject_cart`]) 자리도 꺼진다. 받은 자리 번호, 자리가 없거나 칩이 없으면 `None`
pub fn attach_audio<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, n: usize, midi: bool) -> Option<usize> {
    let k = audio_seat_for(&m.dev, n)?;
    let a = &mut m.dev.ext.msx_audio[k];
    a.opl.as_ref()?;
    a.enable(true, Some(n as u8), 1 << k);
    a.mm_midi.set_present(midi);
    m.io.invalidate();
    m.sync_int();
    Some(k)
}

/// MoonSound(OPL4)를 켜거나 끈다 (9.0.23 `msx_moonsound_enable`: 웨이브 롬·램(`moon_rom`·`moon_ram`)이 끼워져 있어야 켜짐, 칩 리셋). I/O 사슬 다시. 기계 리셋은 안 함.
/// 특수 카트리지 34 (MoonSound) — 기종 config.ini 의 MoonSound 줄 없이도
pub fn enable_moonsound<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.ext.moon.enable(on, None);
    m.io.invalidate();
}

/// MoonSound 카트리지(이미 슬롯 `n` 에 꽂은 빈 롬)에 칩을 잇는다 (9.0.23 `moon_insert`): 켜고 칩 리셋, 그 카트리지를 뽑으면([`eject_cart`]) 꺼진다.
/// 이미 켜져 있으면(기종 내장이나 다른 슬롯 — 포트가 고정이라 실기도 한 대) 아무것도 안 하고 `false`. 웨이브 롬·램이 없어도 `false`
pub fn attach_moonsound<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, n: usize) -> bool {
    if m.dev.ext.moon.moon_dev && m.dev.ext.moon.slot != Some(n as u8) {
        return false;
    }
    m.dev.ext.moon.enable(true, Some(n as u8));
    m.io.invalidate();
    m.dev.ext.moon.moon_dev
}

/// 한 대만 되는 롬 카트리지(X86 Multimedia — 포트 고정)가 슬롯 `n` 이 아닌 곳에 이미 있는가 (그러면 `mapper` 를 `n` 에 못 꽂음).
/// X86 Network 는 유선 59·무선 68 을 합친 카트리지 한 대(`cartctl` 의 `x86_in_other_slot` 이 59·68 을 같은 종류로 보고 막음)라 여기서는 막지 않는다 — [`net_select`]
pub fn one_only_busy<O: IoObserver>(m: &Msx<'_, O>, n: usize, mapper: Mapper) -> bool {
    matches!(mapper, Mapper::Mmedia | Mapper::Y8960) && m.slots.carts.iter().enumerate().any(|(i, c)| i != n && c.as_ref().is_some_and(|c| c.mapper == mapper))
}

/// 켜진 네트워크 카트리지의 슬롯 (`None` = 모두 꺼짐 또는 네트워크 카트리지 없음)
pub fn net_on_slot<O: IoObserver>(m: &Msx<'_, O>) -> Option<usize> {
    m.ext.net.on.map(usize::from).filter(|&s| m.slots.carts.get(s).and_then(Option::as_ref).is_some_and(|c| c.mapper == Mapper::Net))
}

/// 꺼진 카트리지를 슬롯에서 숨긴 것이 [`net_select`] 로 맞춰져 있는가
pub fn net_applied<O: IoObserver>(m: &Msx<'_, O>) -> bool {
    m.ext.net.applied
}

/// 네트워크 카트리지 중 슬롯 `on` 의 것만 켠다 (`None` = 모두 끔). 켜진 것은 슬롯에 보이고 포트 28h~2Bh 카드를 쓰며, **꺼진 카트리지는 슬롯에서 보이지 않는다**
/// (롬·후크가 없는 빈 슬롯 — 마스터님 결정 2026-11-28: 카트리지는 그 드라이버가 동작할 때만 켬, 한 번에 하나). 바꾸면 카드는 새로(리셋). 기계 리셋은 안 함
/// (롬 INIT 은 다음 리셋 때). `on` 이 네트워크 카트리지가 아니면 모두 끈다.
pub fn net_select<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, on: Option<usize>) {
    let on = on.filter(|&s| m.dev.slots.carts.get(s).and_then(Option::as_ref).is_some_and(|c| c.mapper == Mapper::Net));
    if on.map(|s| s as u8) != m.dev.ext.net.on {
        m.dev.ext.net.card.reset();
    }
    m.dev.ext.net.on = on.map(|s| s as u8);
    net_apply(m);
}

/// 상태를 불러온 뒤 ([`Msx::state_fixup`] 다음): 켜진 네트워크 카트리지만 슬롯에 보이게 다시 맞춘다 (네트워크 카트리지가 없으면 아무 일 없음)
pub(crate) fn net_reapply<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    if m.dev.slots.carts.iter().flatten().any(|c| c.mapper == Mapper::Net) {
        net_apply(m);
    }
}

/// 켜진 것은 슬롯에 보이고 나머지 네트워크 카트리지는 숨긴다 ([`net_select`])
fn net_apply<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) {
    let on = m.dev.ext.net.on.map(usize::from);
    for i in 0..CART_SLOTS {
        let Some(c) = m.dev.slots.carts[i].as_ref().filter(|c| c.mapper == Mapper::Net) else { continue };
        if Some(i) == on {
            c.map(&mut m.mem);
        } else {
            for b in 0..8 {
                m.mem.slot_rd[c.slot][c.sub][b] = crate::mem::FF_BLOCK;
                m.mem.slot_wr[c.slot][c.sub][b] = crate::mem::DISCARD_BLOCK;
            }
        }
    }
    m.dev.ext.net.applied = true;
    m.dev.update_net();
    m.io.invalidate();
    m.remap();
}

/// MoonSound 가 켜져 있고 슬롯 `n` 의 것이 아닌가 (그 슬롯에 MoonSound 를 더 꽂으면 실기 한도를 넘음)
pub fn moonsound_busy<O: IoObserver>(m: &Msx<'_, O>, n: usize) -> bool {
    m.ext.moon.moon_dev && !m.ext.moon.by_sw && m.ext.moon.slot != Some(n as u8)
}

/// 디스크 인터페이스 카트리지를 슬롯 `n` 에 꽂는다 (9.0.23 `msx_insert_disk_interface`: 일반 롬 + FDC 종류 `kind`(57 TC8566AF·64 내셔널·65 필립스 …)를 그 슬롯에).
/// 빼면 [`eject_cart`] 가 `fdc_kind` 를 0 으로 (기종 내장 디스크 롬이 아니면)
pub fn insert_disk_interface<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, rom: &[u8], kind: i32) -> bool {
    if !insert_cart(m, n, rom, Mapper::Plain) {
        return false;
    }
    let Some(&Some((ps, ss))) = m.dev.slots.cart_at.get(n) else { return false };
    let d = &mut m.dev;
    if d.media.fdc_builtin && d.media.fdc_home.is_none() {
        d.media.fdc_home = Some((d.media.fdc_kind, d.media.fdc_ps, d.media.fdc_ss, d.media.fdc_subslotted));
    }
    d.media.fdc_kind = kind;
    d.media.fdc_ps = ps;
    d.media.fdc_ss = ss;
    d.media.fdc_subslotted = m.mem.subslotted[ps];
    m.io.invalidate();
    m.remap();
    true
}

impl<O: IoObserver> Msx<'_, O> {
}

/// 소프트웨어 GM 음원(FM 방식)을 켜거나 끈다(`None`). 메모리는 껍데기가 `Gm5` 크기(약 1.1 MiB)로 잡아 빌려 준다. 켜면 GT 인스턴스를 리셋해 FM 방식으로.
pub fn enable_soft_midi<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, g: Option<&'static mut crate::gmsynth::Gm5>) {
    m.dev.midi_home();
    m.dev.ext.synth.gm = g;
    let fx = m.dev.ext.synth.fx;
    if let Some(g) = m.dev.ext.synth.gm.as_deref_mut() {
        g.reset(crate::gmsynth::GM_INST_SOLO);
        g.set_mode(crate::gmsynth::GM_INST_SOLO, crate::gmsynth::GmMode::Fm);
        g.fx_set(if fx.on { fx.rev } else { 100 }, if fx.on { fx.cho } else { 100 }, if fx.on { fx.len } else { 100 }); // 새 음원에도 공간 음향 (9.0.23 은 전역 값)
    }
    m.dev.ext.synth.level_refresh();
}

/// MIDI 기계 틀(9.0.23 `midi_bus`)을 꽂거나 뺀다(`None` = 예전처럼 GT 인스턴스 하나). 꽂으면 기계마다 음원을 정한다 ([`Msx::midi_apply`]).
pub fn enable_midibus<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, b: Option<&'a mut crate::mididev::MidiBus>) {
    m.dev.midi_home();
    m.dev.ext.synth.midibus = b;
    m.dev.ext.synth.midi_dev_eng = [MidiEngine::None; crate::mididev::MIDI_DEV_MAX];
    m.dev.midi_apply();
    if m.dev.ext.synth.midibus.is_none() {
        midi_synth_changed(&mut m.dev);
    }
}

/// MT-32/CM-32L 음원을 꽂거나 뺀다(`None`). 롬은 껍데기가 `open` 으로 미리 열어 둘 것. 고른 방식이 `Mt32` 이면 이 음원이 소리를 낸다 (닫혀 있으면 FM·SoundFont 로).
pub fn enable_mt32<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, s: Option<&'static mut crate::mt32::Synth>) {
    m.dev.midi_home();
    m.dev.ext.synth.mt32 = s;
    let fx = m.dev.ext.synth.fx;
    if let Some(e) = m.dev.ext.synth.mt32.as_deref_mut() {
        mt32_dac_apply(e, fx.real); // 9.0.23 `mt32w_open` 끝의 `dac_apply`·`rev_apply`
        mt32_rev_apply(e, fx.mt_rev);
    }
    midi_synth_changed(&mut m.dev);
}

/// CM-32P(CM-64 의 PCM 쪽)를 MT-32 에 붙이거나(`s` = 켜 둔 보드와 풀어 둔 웨이브 공간 4 MiB) 뗀다(`None`). 붙으면 MT-32 가 소리를 낼 때
/// 같은 MIDI 를 받아 채널 11~16 을 맡고 소리를 더한다 (MT-32 는 2~10). MT-32 가 없으면 아무 소리도 안 난다.
pub fn enable_cm32p<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, s: Option<(&'static mut crate::cm32p::board::Cm32p, &'static [u8])>) {
    m.dev.midi_home();
    match s {
        Some((c, w)) => {
            c.reset();
            m.dev.ext.synth.cm = Some(c);
            m.dev.ext.synth.cm_waves = Some(w);
        }
        None => {
            m.dev.ext.synth.cm = None;
            m.dev.ext.synth.cm_waves = None;
        }
    }
    m.dev.ext.synth.level_refresh(); // MT-32 ↔ CM-64 크기 맞춤
}

/// SC-55/SC-55mkII 음원을 꽂거나 뺀다(`None`). 롬은 껍데기가 `load`×5 + `start` 로 미리 켜 둘 것. 꽂으면 롬 부팅(에뮬 시간 3 초)과 GS 리셋 처리(1 초 남짓)를
/// 미리 돌려 버린다(실제 약 1.5 초 — 한꺼번에 돌리므로 실행 중에는 [`Sc55Boot`] 로 나눠 돌린 뒤 [`enable_sc55_booted`] 를 쓸 것).
pub fn enable_sc55<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, s: Option<&'static mut dyn crate::gs::GsSynth>) {
    let mut s = s;
    if let Some(e) = s.as_deref_mut()
        && e.ready()
    {
        let mut b = Sc55Boot::new();
        while !b.step(e, usize::MAX) {}
    }
    enable_sc55_booted(m, s);
}

/// [`enable_sc55`] 와 같되 롬 부팅·GS 리셋을 이미 돌렸다고 보고 그대로 꽂는다 (껍데기가 [`Sc55Boot`] 로 여러 프레임에 나눠 돌린 뒤).
pub fn enable_sc55_booted<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, s: Option<&'static mut dyn crate::gs::GsSynth>) {
    m.dev.midi_home();
    m.dev.ext.synth.sc55 = s;
    m.dev.ext.synth.sc_quiet = 0;
    midi_synth_changed(&mut m.dev);
}

/// SC-55 가 켜진 뒤 롬 부팅(300 덩이) → GS 리셋 → 처리(130 덩이)의 한 단계
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootOp {
    /// 512 표본을 렌더
    Render,
    /// GS 리셋 SysEx 를 보냄
    Reset,
}

/// SC-55 롬 부팅·GS 리셋 처리를 덩이 단위로 나눠 돌리는 진행자: 한꺼번에 돌린 것(`enable_sc55`)과 단계 순서가 똑같다.
#[derive(Clone, Copy, Debug, Default)]
pub struct Sc55Boot {
    i: usize,
}

impl Sc55Boot {
    /// 전체 단계 수 (렌더 300 + 리셋 1 + 렌더 130)
    pub const TOTAL: usize = SC_BOOT_BLOCKS + 1 + SC_WARM_BLOCKS;

    pub fn new() -> Self {
        Self { i: 0 }
    }

    /// 지금까지 끝낸 단계 수
    pub fn done(&self) -> usize {
        self.i
    }

    /// `i` 번째 단계가 무엇인가 (범위 밖이면 `None`)
    pub fn op_at(i: usize) -> Option<BootOp> {
        match i {
            _ if i < SC_BOOT_BLOCKS => Some(BootOp::Render),
            _ if i == SC_BOOT_BLOCKS => Some(BootOp::Reset),
            _ if i < Self::TOTAL => Some(BootOp::Render),
            _ => None,
        }
    }

    /// 다음 단계부터 최대 `max` 개를 `f` 로 돌린다. 모두 끝났으면 true
    pub fn step_with(&mut self, max: usize, f: &mut dyn FnMut(BootOp)) -> bool {
        let mut k = 0;
        while k < max
            && let Some(op) = Self::op_at(self.i)
        {
            f(op);
            self.i += 1;
            k += 1;
        }
        self.i >= Self::TOTAL
    }

    /// 다음 단계부터 최대 `max` 개를 실제 SC-55 로 돌린다. 모두 끝났으면 true
    pub fn step(&mut self, s: &mut dyn crate::gs::GsSynth, max: usize) -> bool {
        let (mut l, mut r) = ([0i32; 512], [0i32; 512]);
        self.step_with(max, &mut |op| match op {
            BootOp::Render => s.render(&mut l, &mut r),
            BootOp::Reset => s.reset(),
        })
    }
}

/// MIDI 음원 방식을 고른다 (9.0.23 `MidiSynth`: Off · Fm · Sf2 · Mt32 · Sc55). 롬이 없거나 SoundFont 가 없으면 SoundFont → FM 으로 떨어진다 (`midi_engine`).
pub fn set_midi_synth<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, s: crate::gmsynth::GmMode) {
    m.dev.ext.synth.midi_synth = s;
    midi_synth_changed(&mut m.dev);
}

/// 방식·음원이 바뀐 뒤: FM·SoundFont 인스턴스의 방식을 맞추고(롬 음원일 때도 떨어질 곳으로 미리), 새로 쓰게 된 MT-32 는 처음 상태로
fn midi_synth_changed<O: IoObserver>(d: &mut Msx<'_, O>) {
    d.midi_home();
    (d.ext.synth.shed, d.ext.synth.cost, d.ext.synth.over) = (false, 0, 0); // 음원·방식을 바꿨으니 다시 시도
    if d.ext.synth.midibus.is_some() {
        d.midi_apply(); // 기계 틀: 기계마다 음원을 다시 정함
        return;
    }
    let want = d.ext.synth.midi_synth;
    if let Some(g) = d.ext.synth.gm.as_deref_mut() {
        g.set_mode(crate::gmsynth::GM_INST_SOLO, want);
    }
    if d.midi_engine() == MidiEngine::Mt32
        && let Some(s) = d.ext.synth.mt32.as_deref_mut()
    {
        // 모든 값 초기화 SysEx (9.0.23 `mt32w_reset`)
        s.parse_stream(&[0xF0, 0x41, 0x10, 0x16, 0x12, 0x7F, 0x00, 0x00, 0x00, 0x01, 0xF7]);
        mt32_rev_apply(s, d.ext.synth.fx.mt_rev);
    }
    d.ext.synth.level_refresh();
}

/// Music Module(NMS-1205)의 MC6850 MIDI UART 를 켜거나 끈다 (9.0.23 `msx_cart_set_uart(UART_MC6850)`): 켜면 마스터 리셋 상태로 시작. I/O 사슬 다시.
/// 자리 0(슬롯 없이 켠 MSX-AUDIO)의 UART — 카트리지로 꽂은 Music Module 은 [`attach_audio`] 가 그 자리의 UART 를 켠다.
pub fn set_mm_midi<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.ext.msx_audio[0].mm_midi.set_present(on);
    m.io.invalidate();
    m.sync_int(); // 꺼지면 IRQ 선도 내림
}

/// 꽂혀 있는 MIDI 단자 비트마스크 (9.0.23 `msx_midi_jacks`): 비트 [`MIDI_JACK_MSXMIDI`]·[`MIDI_JACK_SFG`]·[`MIDI_JACK_MM`]
pub fn midi_jacks<O: IoObserver>(m: &Msx<'_, O>) -> u32 {
    u32::from(m.io.midi.on) << MIDI_JACK_MSXMIDI | u32::from(m.sfg_midi().is_some_and(|u| u.present)) << MIDI_JACK_SFG | u32::from(m.mm_midi().is_some()) << MIDI_JACK_MM
}
/// [`midi_jacks`] 비트 번호 (9.0.23 `MDP_MSXMIDI`·`MDP_SFG`·`MDP_MM`)
pub const MIDI_JACK_MSXMIDI: u32 = 0;
pub const MIDI_JACK_SFG: u32 = 1;
pub const MIDI_JACK_MM: u32 = 2;

impl<O: IoObserver> Msx<'_, O> {
    /// MIDI IN 단자(`MDP_*`)에 바이트 넣기 — 넣은 수 (9.0.23 `msx_midi_in_to`: 그 단자가 없으면 0, 받기 큐가 차면 거기까지)
    pub fn midi_in_to(&mut self, jack: u8, b: &[u8]) -> usize {
        match jack {
            crate::mididev::MDP_MSXMIDI => self.io.midi.rx_in(b),
            crate::mididev::MDP_SFG => self.sfg_midi_mut().map_or(0, |u| u.rx_in(b)),
            crate::mididev::MDP_MM => self.mm_midi_mut().map_or(0, |u| u.rx_in(b)),
            _ => 0,
        }
    }

    /// 공간 음향·MT-32 소리 설정을 바꾼다 (9.0.23 `fx_apply`: 바뀐 것만 — MT-32 실기 소리·시작 리버브는 열려 있는 MT-32 에 바로, 공간 음향 세기는 모든 GM 인스턴스에).
    /// 껍데기가 프레임마다 불러도 된다(같은 값이면 아무 일도 안 함). 음원이 나중에 꽂히면 그때 저장해 둔 값이 들어간다.
    pub fn set_midi_fx(&mut self, fx: MidiFx) {
        let fx = fx.clamped();
        let old = self.ext.synth.fx;
        if fx != old {
            self.midi_home();
        }
        if fx == old {
            return;
        }
        self.ext.synth.fx = fx;
        let on = |v: i32| if fx.on { v } else { 100 };
        if let Some(g) = self.ext.synth.gm.as_deref_mut()
            && (fx.on, fx.rev, fx.cho, fx.len) != (old.on, old.rev, old.cho, old.len)
        {
            g.fx_set(on(fx.rev), on(fx.cho), on(fx.len));
        }
        if let Some(s) = self.ext.synth.mt32.as_deref_mut() {
            if fx.real != old.real {
                mt32_dac_apply(s, fx.real);
            }
            if fx.mt_rev != old.mt_rev {
                mt32_rev_apply(s, fx.mt_rev);
            }
        }
    }
}

/// Joyrex PSG(TI SN76489, 포트 F0h 쓰기 전용)를 켜거나 끈다 — 9.0.23 `msx_joyrex_enable`: 칩을 새로 리셋하고 프레임 버퍼를 비우고 I/O 사슬 다시. 기계 리셋은 안 함.
pub fn enable_joyrex<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    let now = m.cpu.cycles;
    m.dev.ext.joyrex.on = on;
    m.dev.ext.joyrex.sw_off = false;
    m.dev.ext.joyrex.sn.reset(now);
    m.dev.ext.joyrex.sn.buf_n = 0;
    m.io.invalidate();
}

/// Dual MSX PSG(특수 카트리지 75: 자기 AY-3-8910/YM2149 를 포트 10h~12h 에)를 켜거나 끈다 — 9.0.23 `msx_dualpsg_enable`: 그 카트리지의 PSG 를 새로 리셋하고
/// (리셋이 프레임 버퍼도 비움) I/O 사슬 다시. 기계 리셋은 안 함. 10h = 레지스터 번호, 11h = 값 쓰기, 12h = 읽기. 믹서 채널은 `Ch::Dual`.
/// 칩은 이 카트리지 것이라 같이 꽂힌 Yamanooto·MFR SCC+ 의 PSG 는 건드리지 않는다 (9.0.23 은 공용 `psg2` 를 리셋).
pub fn enable_dual_psg<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    let now = m.cpu.cycles;
    m.dev.ext.dual.on = on;
    m.dev.ext.dual.sw_off = false;
    m.dev.ext.dual.psg.reset(now);
    m.io.invalidate();
}

/// Matsushita 앞면 스위치(포트 41h 비트 7 이 0)를 바꾼다 (9.0.23 프런트엔드 `M->fw.mat_switch`). 포트 모양은 그대로라 사슬은 안 건드림.
pub fn set_mat_switch<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.sys.mat_switch = on;
}

/// 프린터 출력을 켜거나 끈다 (9.0.23 프런트엔드 `M->prn_on = prn_mode != 0`). I/O 사슬 다시 (포트는 늘 사슬에 있지만 보이는 모양이 바뀜).
pub fn set_printer<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) {
    m.dev.io.printer.on = on;
    m.io.invalidate();
}

/// FM Towns 음원(YM2612 + RF5C68)을 켜거나(`mem` = 장치 상태 [`FmtDev`], 호출 쪽이 따로 잡음) 끈다(`None`) — 9.0.23 `msx_fmtown_enable`:
/// 켜면 장치 변수·칩 리셋, I/O 사슬 다시. 슬롯은 쓰지 않는다. VGM 서비스(1Eh·1Fh)는 [`enable_vgmsvc`] 로 따로 달고, 켜거나 끌 때 그 곡 버퍼 상태도 처음으로(9.0.23 `memset(fmd)`).
pub fn enable_fmtown<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut FmtDev>) {
    m.dev.ext.fmd = mem;
    if let Some(d) = m.dev.ext.fmd.as_deref_mut() {
        d.reset();
    }
    if let Some(g) = m.dev.ext.vgs.as_deref_mut() {
        g.reset();
    }
    m.io.invalidate();
}

/// 실행 중 FM Towns 장치를 끈다 (9.0.23 `msx_fmtown_enable(M, 0)`: 장치만 끄고 I/O 사슬 다시 — VGM 서비스는 건드리지 않음). 빌려 준 메모리는 돌려준다.
pub fn disable_fmtown<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>) -> Option<&'a mut FmtDev> {
    let d = m.dev.ext.fmd.take();
    m.io.invalidate();
    d
}

/// VGM 서비스(포트 1Eh·1Fh, 곡 파일 버퍼)를 달거나(`mem` = [`VgmBuf`], 호출 쪽이 0 으로 채운 큰 메모리를 빌려 줌) 뗀다(`None`). 9.0.23 은 늘 있으므로 껍데기는 부팅 때 한 번 단다.
pub fn enable_vgmsvc<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut VgmBuf>) {
    m.dev.ext.vgs = mem;
    if let Some(g) = m.dev.ext.vgs.as_deref_mut() {
        g.reset();
    }
    m.io.invalidate();
}

/// X86 Multimedia 영상의 썸네일 결과 캐시 자리를 단다 (`None`·빈 조각 = 꺼짐 — 자리를 못 잡은 판). 영상 장치가 달린 뒤에 부름
pub fn enable_thumb_cache<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'static mut [crate::mmthumbcache::ThumbEnt]>) {
    if let Some(v) = m.dev.ext.mm.mmv.as_deref_mut() {
        v.set_thumb_cache(mem);
    }
}

/// X86 Multimedia 소리 장치(`mem` = [`MvSnd`])와 USB 직접 접근 상자(`usb` = [`MmUsb`], 영상 포트 틀 24h~27h 용)를 달거나 뗀다(`None`) — 둘 다 호출 쪽이 0 으로 채운 메모리에 따로 잡는다. 포트 2Ch~2Fh 는 `Mapper::Mmedia` 카트리지가 꽂혀 있을 때만 보인다
/// (9.0.23 `msx_insert_cart` 의 `mvsnd_reset`: 달면 STOP·FIFO 비움·fps 15·음량 100). 영상(24h~27h)은 아직 없음 — 기획안 §8-20.
pub fn enable_mmedia<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut MvSnd>, usb: Option<&'a mut MmUsb>, vid: Option<&'a mut MmVid>) {
    m.dev.ext.mm.mvs = mem;
    m.dev.ext.mm.mmu = usb;
    m.dev.ext.mm.mmv = vid;
    if let Some(d) = m.dev.ext.mm.mvs.as_deref_mut() {
        d.reset();
    }
    if let Some(v) = m.dev.ext.mm.mmv.as_deref_mut() {
        v.reset();
    }
    if let Some(u) = m.dev.ext.mm.mmu.as_deref_mut() {
        u.reset();
    }
    m.dev.sync_usb_cap();
    m.io.invalidate();
}

/// 달려 있는 MP4 재생 엔진
pub fn mp4_engine<'m, 'a, O: IoObserver>(m: &'m mut Machine<'a, Msx<'a, O>>) -> Option<&'m mut (dyn Mp4Engine + 'a)> {
    m.dev.ext.mm.mp4e.as_deref_mut()
}

/// 재생하려고 연 동영상의 화면 번호 (없으면 `None`)
pub fn mp4_video_scr<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> Option<i32> {
    m.dev.ext.mm.mp4e.as_deref()?.video_scr()
}

/// 영상 소리가 귀에 들리기까지의 지연 (ms)을 알려 줌 — 그림을 그만큼 늦춤
pub fn mp4_sound_lag<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, ms: u32) {
    if let Some(v) = m.dev.ext.mm.mmv.as_deref_mut() {
        v.set_sound_lag(ms);
    }
}

/// 끝난 MP4 썸네일의 단계별 프레임 수 (시험판 로그)
pub fn take_thumb_ticks<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) -> Option<[u16; 4]> {
    m.dev.ext.mm.mmv.as_deref_mut()?.take_thumb_ticks()
}

/// 영상 명령 기록을 하나 가져감 (시험판 로그)
pub fn take_video_note<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>) -> Option<([u8; 16], u32)> {
    m.dev.ext.mm.mmv.as_deref_mut()?.take_note()
}

/// 영상 명령 요약 (시험판 로그): [포트 쓰기, 명령 바이트, 받은 명령 합, OPEN 수, PLAY 수, 오류 수, 마지막 명령, 상태, TEXT 끝 수] — 영상 카트리지가 없으면 `None`
pub fn video_summary<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> Option<[u32; 9]> {
    Some(m.dev.ext.mm.mmv.as_deref()?.diag_summary())
}

/// 지금 연 영상이 OPEN P4 = 16 (SUPERIMPOSE) 인가 — 이때만 원래 화질 그림을 겹침
pub fn mp4_superimpose<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> bool {
    m.dev.ext.mm.mmv.as_deref().is_some_and(crate::mmvid::MmVid::superimpose)
}

/// 동영상 위에 겹쳐 그릴 원래 화질 그림 (없으면 `None`)
pub fn mp4_overlay<'m, O: IoObserver>(m: &'m Machine<'_, Msx<'_, O>>) -> Option<crate::mmplay::Overlay<'m>> {
    m.dev.ext.mm.mp4e.as_deref()?.overlay()
}

/// MP4 재생 엔진을 달거나 뗀다(`None`). 엔진이 있으면 IDENT 의 MP4 비트(08h)가 서고 MP4·MOV 열기가 해독으로 이어진다 — 엔진 메모리(수십 MB)는 호출 쪽이 따로 잡는다
pub fn enable_mp4<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, eng: Option<&'a mut dyn Mp4Engine>) {
    m.dev.ext.mm.mp4e = eng;
}

/// X86 Multimedia 글자 그리기(TEXT 30h)에 쓸 글꼴을 끼운다 — `small` = 기본(9.0.23 `font_t9`), `big` = 높이 11 이상 요청용(없으면 기본으로). `None` 이면 TEXT 는 오류이고 IDENT 능력 bit2 도 꺼진다.
pub fn enable_text<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, small: Option<&'a dyn crate::mmtext::TextFont>, big: Option<&'a dyn crate::mmtext::TextFont>) {
    m.dev.ext.mm.text_font = small;
    m.dev.ext.mm.text_font_big = big;
}

/// 영상의 V9990 출력용 작업 메모리를 달거나 뗀다(`None`). Gfx9000 도 켜져 있어야 화면 13·14 가 열리고 IDENT 의 V9990 비트(40h)가 선다
pub fn enable_mmv9<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<V9Mem<'a>>) {
    m.dev.video.v9w = mem;
}

/// 카트리지 자체 화면(P4 = 15)의 그림 버퍼를 달거나 뗀다(`None`). 뗄 때 자체 화면으로 내보내던 영상은 꺼진다 (다음 틱에 MSX 화면으로 돌아감)
pub fn enable_mmcart<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut [u32]>) {
    m.dev.video.cartw = mem;
}

/// 셸이 그리기 위해 읽는 카트리지 자체 화면: 켜짐·크기·`seq`·그림 점 (버퍼가 없으면 `None`)
#[derive(Clone, Copy, Debug)]
pub struct CartView<'m> {
    pub active: bool,
    pub w: u32,
    pub h: u32,
    pub seq: u32,
    /// 이번에 연 영상이 자체 화면용 (화면이 꺼진 뒤에도 STOP 까지 참 — 이때 엔진은 VDP 용 겹치기·검정 띠를 쓰면 안 됨)
    pub mode: bool,
    pub pix: &'m [u32],
}

/// 카트리지 자체 화면을 읽기 전용으로 본다 (켜져 있지 않아도 `Some` — `active` 로 가림)
pub fn cart_view<'m, O: IoObserver>(m: &'m Machine<'_, Msx<'_, O>>) -> Option<CartView<'m>> {
    let pix = m.dev.video.cartw.as_deref()?;
    let mmv = m.dev.ext.mm.mmv.as_deref()?;
    let c = mmv.cart_screen();
    let n = (c.w as usize) * (c.h as usize);
    Some(CartView { active: c.active && n != 0 && pix.len() >= n, w: c.w, h: c.h, seq: c.seq, mode: mmv.cart_mode(), pix: &pix[..n.min(pix.len())] })
}

/// 셸이 알리는 그림 칸 크기 — 다음에 열 자체 화면 크기를 고르는 힌트 (0 = 모름)
pub fn mm_cart_target<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, w: u32, h: u32) {
    if let Some(v) = m.dev.ext.mm.mmv.as_deref_mut() {
        v.set_cart_target(w, h);
    }
}

/// Geo3D 를 켜거나(`mem` = 74 KiB 상태, 호출 쪽이 따로 잡음) 끈다(`None`) — 9.0.23 `msx_geo3d_enable`: 새로 켜면 엔진 리셋, 끄면 예약된 사건 취소, I/O 사슬 다시.
/// 포트 9Dh·9Fh 는 VDP 가 V9968 일 때만 보인다(V9968 롬팩이 둘을 같이 켠다).
pub fn enable_geo3d<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut Geo3d>) {
    m.dev.ext.geo3d = mem;
    if let Some(g) = m.dev.ext.geo3d.as_deref_mut() {
        g.reset();
    } else {
        m.sched.cancel(Event::Geo3d);
    }
    m.io.invalidate();
}

/// V9968(MSX2++ VDP)을 켜거나(`vram_x` = 위쪽 VRAM 128 KiB [`crate::vdp::VRAM`] 바이트) 끈다(`None` → 기종 원래 VDP 종류) — 9.0.23 `msx_v9968_enable`:
/// 본체 VDP 를 그 자리에서 바꾸고(VRAM 내용·줄 수는 두고 칩만 리셋) 포트 9Ch 를 I/O 사슬에 넣는다. 카트리지 슬롯은 쓰지 않는다(내장형).
/// (부팅 때 VDP 종류는 [`resolve_vdp_kind`] 로 정해지고 [`build`] 가 처음부터 맞춰 만든다 — 이 함수는 시험·헤드리스 도구·[`set_vdp_v9968`] 용)
pub fn enable_v9968<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, vram_x: Option<&'a mut [u8]>) {
    let kind = if vram_x.is_some() { VdpKind::V9968 } else { m.dev.video.vdp_base };
    m.dev.video.vdp.set_kind(kind, vram_x);
    m.io.invalidate();
}

/// [`set_vdp_v9968`] 로 바꿀 수 있는가 (바꾸지는 않음) — 이미 그 종류이거나, V9968 로 바꾸려면 위쪽 VRAM 128 KiB 가 잡혀 있어야 한다
pub fn can_set_vdp_v9968<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, on: bool) -> bool {
    m.dev.video.vdp.v9968 == on || !on || m.dev.video.vdp.vram_x.len() >= crate::vdp::VRAM
}

/// 상태 불러오기용: 본체 VDP 를 V9968(`on`) 또는 기종 원래 VDP 로 그 자리에서 바꾼다 (설정은 그대로). 이미 그 종류면 아무것도 안 함(`true`).
/// V9968 로 바꾸려는데 위쪽 VRAM 128 KiB 가 안 잡혀 있으면(부팅 때 V9968 이 아니었음) 바꿀 수 없어 `false`
pub fn set_vdp_v9968<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, on: bool) -> bool {
    if m.dev.video.vdp.v9968 == on {
        return true;
    }
    if on && m.dev.video.vdp.vram_x.len() < crate::vdp::VRAM {
        return false;
    }
    let kind = if on { VdpKind::V9968 } else { m.dev.video.vdp_base };
    m.dev.video.vdp.set_kind(kind, None);
    m.io.invalidate();
    true
}

/// Gfx9000(V9990)을 켜거나(`mem` = [`crate::v9990::MEM_BYTES`] 이상) 끈다(`None`) — 9.0.23 `msx_v9990_enable`:
/// 새로 켜면 초기화, I/O 사슬 다시. 기계 리셋은 안 함.
pub fn enable_v9990<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mem: Option<&'a mut [u8]>) {
    if let Some(vid) = m.dev.ext.mm.mmv.as_deref_mut() {
        vid.v9_detach(m.dev.video.v9.as_mut(), m.dev.ext.mm.mp4e.as_deref_mut()); // 영상을 내보내던 중이면 옛 화면을 끔 (mmvid_set_v9990 가 다른 값을 받음)
    }
    m.dev.video.v9 = mem.map(V9990::new);
    m.io.invalidate();
}

/// Makoto(SuperSoniqs YM2608)를 켜거나(`ram` = ADPCM-B 샘플 램 [`MAKOTO_RAM_SIZE`] 이상, `rom` = ADPCM-A 리듬 롬 8 KiB — 비어 있어도 되지만 리듬은 소리 안 남) 끈다(`None`)
/// — 9.0.23 `msx_makoto_enable`: 켜면 칩을 새로 만들어 해상도 MIN 으로 리셋, I/O 사슬 다시. 기계 리셋은 안 함.
pub fn enable_makoto<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, ram: Option<&'a mut [u8]>, rom: &'a [u8]) {
    m.dev.ext.makoto.enable(ram, rom);
    m.io.invalidate();
}

/// 카트리지 꽂기에 필요한 영역 바이트 (롬 버퍼를 플래시 칩 크기까지 + 매퍼 덧 블록) — [`Spec::arena_bytes`] 에 더할 값
pub fn cart_bytes(mapper: Mapper, file_size: usize) -> usize {
    Cart::arena_blocks(mapper, file_size) * BLOCK
}

/// 카트리지를 슬롯 `n`(0 = A, 1 = B)에 꽂는다 (9.0.23 headless 의 `msx_cart_alloc_size` 채움 + `msx_insert_cart`: 카트리지 리셋 + 칸 다시.
/// 기계 리셋은 안 함). 롬은 영역의 남은 블록에 둔다([`cart_bytes`] 만큼 잡을 것). 슬롯이 없거나, 다루지 않는 매퍼거나, 크기·자리가 안 맞으면 `false`.
pub fn insert_cart<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, rom: &[u8], mapper: Mapper) -> bool {
    insert_cart_src(m, n, rom.len(), mapper, &mut |mem, first, blocks| load(mem, first, blocks, rom))
}

/// [`insert_cart`] 와 같되 롬 내용이 파일이 아니라 "바이트 `byte` 를 `size` 개"(나머지 FFh)일 때 — RAM·SCC·Ese·MegaRAM·플래시 같은 빈 카트리지를
/// 롬 조각을 따로 만들지 않고 영역에 바로 채운다 (9.0.23 `memset(cart_buf, ..)` + `msx_insert_cart`)
pub fn insert_cart_fill<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, byte: u8, size: usize, mapper: Mapper) -> bool {
    insert_cart_src(m, n, size, mapper, &mut |mem, first, blocks| {
        let r = mem.region_mut(first, usize::from(blocks));
        r.fill(0xFF);
        let k = size.min(r.len());
        r[..k].fill(byte);
    })
}

/// Y8960 카트리지의 칩 메모리를 끼운다 (껍데기가 잡음 — 한 번 끼워 두면 카트리지를 빼고 꽂아도 다시 씀)
/// 기종에 붙박인 Y8960 이 있으면(형식 207) 내장판으로 켠다.
pub fn enable_y8960<'a, O: IoObserver>(m: &mut Machine<'a, Msx<'a, O>>, mut y: crate::y8960::Y8960<'a>) {
    y.core.builtin = has_builtin_y8960(&m.dev);
    if y.core.builtin {
        y.power_on(m.cpu.cycles);
    }
    m.dev.ext.y8960 = Some(y);
}

/// 기종에 Y8960 이 붙박여 있는가 (내장 카트리지 자리) — 껍데기가 이것이면 칩 메모리를 잡아 [`enable_y8960`]
pub fn has_builtin_y8960<O: IoObserver>(m: &Msx<'_, O>) -> bool {
    m.slots.carts.iter().skip(CART_SLOTS).flatten().any(|c| c.mapper == Mapper::Y8960)
}

/// Y8960 카트리지를 슬롯 `n` 에 꽂는다 (칩은 [`enable_y8960`] 으로 먼저). `bios` = 확장 BASIC 롬(BANK#0 부터, 128 KiB 까지) — 비어 있으면 ROM 자리도 빈 채
/// 소리만 쓴다. 카트리지 SRAM 256 KiB 를 영역에 잡는다. 꽂으면 전원을 켠 상태
pub fn insert_y8960<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, bios: &[u8]) -> bool {
    use crate::y8960::{BIOS_SIZE, SRAM_SIZE};
    if m.dev.ext.y8960.is_none() {
        return false;
    }
    let ok = insert_cart_src(m, n, SRAM_SIZE, Mapper::Y8960, &mut |mem, first, blocks| {
        let r = mem.region_mut(first, usize::from(blocks));
        r.fill(0);
        r[..BIOS_SIZE].fill(0xFF);
        let k = bios.len().min(BIOS_SIZE);
        r[..k].copy_from_slice(&bios[..k]);
    });
    if ok {
        let now = m.cpu.cycles;
        if let Some(y) = m.dev.ext.y8960.as_mut() {
            y.power_on(now);
        }
    }
    ok
}

fn insert_cart_src<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, len: usize, mapper: Mapper, fill: &mut dyn FnMut(&mut MemoryMap<'_>, u16, u16)) -> bool {
    let Some(&Some((ps, ss))) = m.dev.slots.cart_at.get(n) else { return false };
    if one_only_busy(&m.dev, n, mapper) {
        return false; // X86 Multimedia·X86 Network 는 포트가 고정이라 한 대 (2026-11-28 마스터님 결정)
    }
    if m.dev.slots.carts[n].is_some() {
        eject_cart(m, n); // 9.0.23 cart_remove: 이미 꽂힌 카트리지는 먼저 뺀다
    }
    let size = cart::buffer_size(mapper, len);
    let need = Cart::arena_blocks(mapper, len);
    let first = m.dev.sys.free_block;
    if !mapper.supported() || len == 0 || !cart::size_ok(mapper, size) || usize::from(first) + need > m.mem.blocks() {
        return false;
    }
    fill(&mut m.mem, first, size.div_ceil(8192) as u16);
    m.dev.sys.free_block += need as u16;
    let c = Cart::new(mapper, &mut m.mem, first, size, ps, ss);
    c.reset_ram(&mut m.mem);
    c.map(&mut m.mem);
    let c = m.dev.slots.carts[n].insert(c);
    if c.mapper.has_psg() {
        c.psg.reset(m.cpu.cycles); // 카트리지 안 PSG: 꽂을 때 새 칩 (뽑으면 카트리지와 같이 사라짐)
    }
    m.io.invalidate(); // 카트에 딸린 I/O 장치 (9.0.23 msx_io_rebuild) — HBI-55 포트 B0h~B3h 등
    m.dev.update_ide_compat();
    m.mem.hide_fdc = m.dev.vhd_on(); // 가상 디스크가 플로피도 맡음 → 기종 디스크 롬의 "AB" 머리를 숨김 (9.0.23 vhd_hide_fdc)
    if mapper == Mapper::Net {
        // 네트워크 카트리지: 꽂으면 새 카드 (명령 틀은 그 카트리지 자리 — 2026-11-28). 합친 카트리지는 한 슬롯뿐이지만(2026-12-20),
        // 이미 켜진 다른 네트워크 카트리지가 있으면 이것은 꺼진 채로 (셸이 [`net_select`] 로 다시 정함), 없으면 이것을 켠다
        m.dev.ext.net.card.reset();
        if net_on_slot(&m.dev).is_none() {
            m.dev.ext.net.on = Some(n as u8);
        }
        net_apply(m);
    }
    m.dev.update_net();
    m.dev.update_sfg(m.cpu.cycles);
    m.remap();
    true
}

/// 카트리지 슬롯 `n` 에서 카트리지를 뺀다 (9.0.23 `msx_eject_cart`: 슬롯 칸을 비우고 I/O·소리 장치를 다시 맞춤. 기계 리셋은 안 함).
/// 영역 끝에서 가져온 롬 자리면 돌려줘 다음 카트리지가 쓴다 (뒤에 다른 카트리지를 꽂았으면 다시 켤 때까지 안 돌아옴 — [`cart_space`]). 있었으면 `true`.
/// 기종 내장 자리(`n >= CART_SLOTS`)는 못 뺀다.
pub fn eject_cart<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    if n >= CART_SLOTS {
        return false;
    }
    let Some(c) = m.dev.slots.carts[n].take() else { return false };
    let d = &mut m.dev;
    if d.media.fdc_kind != 0 && (!d.media.fdc_builtin || d.media.fdc_home.is_some()) && d.media.fdc_ps == c.slot && (!d.media.fdc_subslotted || d.media.fdc_ss == c.sub) {
        (d.media.fdc_kind, d.media.fdc_ps, d.media.fdc_ss, d.media.fdc_subslotted) = d.media.fdc_home.take().unwrap_or((0, d.media.fdc_ps, d.media.fdc_ss, d.media.fdc_subslotted)); // 디스크 인터페이스 카트리지를 뺌 (기종 내장 디스크 롬이면 그대로)
    }
    for b in 0..8 {
        m.mem.slot_rd[c.slot][c.sub][b] = crate::mem::FF_BLOCK;
        m.mem.slot_wr[c.slot][c.sub][b] = crate::mem::DISCARD_BLOCK;
    }
    let need = Cart::arena_blocks(c.mapper, c.size as usize) as u16;
    if c.first.checked_add(need) == Some(m.dev.sys.free_block) {
        m.dev.sys.free_block = c.first;
    }
    // 그 카트리지의 MSX-AUDIO 자리(칩·MIDI UART)도 함께 꺼짐 (9.0.23 audio_eject — 기종 내장·슬롯 없는 자리는 그대로)
    let mut irq = false;
    for a in m.dev.ext.msx_audio.iter_mut().filter(|a| a.opl_dev && a.slot == Some(n as u8)) {
        let p = a.ports;
        a.enable(false, None, p);
        irq |= a.mm_midi.present;
        a.mm_midi.set_present(false);
    }
    if c.mapper == Mapper::Y8960 {
        // 타이머 IRQ 선을 내림 (칩 메모리는 남겨 다시 씀)
        irq = true;
    }
    // X86 Multimedia·Network: 장치는 바깥 메모리 자리라 남지만 상태는 처음으로 (뽑으면 사라짐 — 다시 꽂으면 새 장치)
    match c.mapper {
        Mapper::Mmedia => m.dev.mmedia_reset(),
        Mapper::Net => {
            m.dev.ext.net.card.reset();
            if m.dev.ext.net.on == Some(n as u8) {
                m.dev.ext.net.on = None; // 켜진 것이 빠짐 — 남은 네트워크 카트리지가 있으면 그것을 켠다 (셸이 다시 정함)
                m.dev.net_default_on();
                net_apply(m);
            }
        }
        _ => {}
    }
    // 그 카트리지의 MoonSound 도 함께 꺼짐 (9.0.23 moon_eject — 기종 내장은 그대로)
    if m.dev.ext.moon.moon_dev && m.dev.ext.moon.slot == Some(n as u8) {
        m.dev.ext.moon.enable(false, None);
        irq = true; // FM 타이머 IRQ 선도 내림
    }
    m.io.invalidate();
    m.dev.update_ide_compat();
    m.dev.update_net();
    m.dev.update_sfg(m.cpu.cycles);
    m.mem.hide_fdc = m.dev.vhd_on(); // 가상 디스크 카트리지가 빠지면 기종 디스크 롬이 다시 보임 (9.0.23 vhd_frame: vhd_hide_fdc = vhd_cart() >= 0)
    m.remap();
    if irq {
        m.sync_int(); // MIDI UART 가 빠지면 IRQ 선도 내림
    }
    true
}

/// 9.0.23 `cart_in_expander`(fe.c:2287): 카트리지 칸 `n` 이 서브슬롯으로 나뉜 기본 슬롯(슬롯 확장기) 안에 있나
pub fn cart_in_expander<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    m.dev.slots.cart_at.get(n).copied().flatten().is_some_and(|(ps, _)| m.mem.subslotted[ps])
}

/// 실행 중 카트리지를 더 꽂을 수 있는 영역 여유 바이트 (영역 남은 블록). 셸은 기계를 만들 때 [`RUNTIME_CART_SPARE`] 를 더해 잡아야 한다
pub fn cart_space<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>) -> usize {
    (m.mem.blocks().saturating_sub(usize::from(m.dev.sys.free_block))) * BLOCK
}

/// 실행 중 카트리지 넣기·바꾸기를 위해 영역에 더 잡아 둘 바이트. 큰 플래시 매퍼(Yamanooto 8 MiB, NEO·ASCII16-X 16 MiB 까지)는 롬이 작아도
/// 칩 크기만큼 잡으므로, 16 MiB 둘이 들어갈 만큼 (4 MiB 이던 때 6.25 MiB Yamanooto 롬이 "NoSpace" — 2026-12-16)
pub const RUNTIME_CART_SPARE: usize = 33 << 20;

/// 롬 DB 가 알려 준 일반 롬 시작 칸을 정한다 (9.0.23 `msx_cart_set_base`: 일반 롬 매퍼만, `block` = 8 KiB 블록 번호 0·2·4). 바꿨으면 `true`
pub fn cart_set_base<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, block: u8) -> bool {
    let Some(Some(c)) = m.dev.slots.carts.get_mut(n) else { return false };
    if !matches!(c.mapper, Mapper::Plain | Mapper::Mirrored) || !matches!(block, 0 | 2 | 4) {
        return false;
    }
    c.plain_base = block;
    c.map(&mut m.mem);
    m.remap();
    true
}

/// 롬 DB 가 알려 준 ASCII8+SRAM 의 SRAM 크기를 정한다 (9.0.23 `msx_cart_set_sram`: 2·32 KB 가 아니면 8 KB). 바꿨으면 `true`
pub fn cart_set_sram<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, kb: i32) -> bool {
    let Some(Some(c)) = m.dev.slots.carts.get_mut(n) else { return false };
    if c.mapper != Mapper::Ascii8Sram {
        return false;
    }
    c.sram_kb = if kb == 2 || kb == 32 { kb as u8 } else { 8 };
    c.map(&mut m.mem);
    m.remap();
    true
}

/// MEGA-SCSI·WAVE-SCSI 카트리지 `n` 의 SRAM 전체 (없으면 `None`). 저장은 셸 몫 (9.0.23 persist.c `MegaSCSI_`·`WaveSCSI_`)
pub fn cart_sram<'x, O: IoObserver>(m: &'x Machine<'_, Msx<'_, O>>, n: usize) -> Option<&'x [u8]> {
    let c = m.dev.slots.carts.get(n)?.as_ref()?;
    matches!(c.mapper, Mapper::MegaScsi | Mapper::WaveScsi).then(|| c.sram(&m.mem))
}

/// 저장 파일에서 SRAM 을 불러온다 (`sram_dirty` 는 안 올림). 그 카트리지가 아니면 `false`
pub fn cart_sram_load<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize, data: &[u8]) -> bool {
    let Some(Some(c)) = m.dev.slots.carts.get_mut(n) else { return false };
    if !matches!(c.mapper, Mapper::MegaScsi | Mapper::WaveScsi) {
        return false;
    }
    c.sram_load(&mut m.mem, data);
    true
}

/// SRAM 이 바뀌었나 (9.0.23 `sram_dirty`)
pub fn cart_sram_dirty<O: IoObserver>(m: &Machine<'_, Msx<'_, O>>, n: usize) -> bool {
    m.dev.slots.carts.get(n).and_then(|c| c.as_ref()).is_some_and(|c| c.sram_dirty)
}

pub fn clear_cart_sram_dirty<O: IoObserver>(m: &mut Machine<'_, Msx<'_, O>>, n: usize) {
    if let Some(Some(c)) = m.dev.slots.carts.get_mut(n) {
        c.sram_dirty = false;
    }
}

fn load(mem: &mut MemoryMap<'_>, first: u16, n: u16, rom: &[u8]) {
    for k in 0..n {
        let b = mem.block_mut(first + k);
        b.fill(0xFF);
        let s = usize::from(k) * b.len();
        if s < rom.len() {
            let e = (s + b.len()).min(rom.len());
            b[..e - s].copy_from_slice(&rom[s..e]);
        }
    }
}

impl crate::state::Field for Pcm {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; da, last, n, t, v);
        v.leave();
    }
}

impl crate::state::Field for MapperRam {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; size, ps, ss, first, reg);
        v.leave();
    }
}

impl crate::state::Field for TurboR {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        crate::st_fields!(v, self; s1990, timer, pause, pcm, reg, cpu, switch_at, timer_base, pcm_ref, pcm_ctrl);
        v.leave();
    }
}

// ---- 상태 저장: 묶음 하나 안에서 끝나는 덩이는 그 묶음이 방문한다 (구조조정 P3-3).
// 기록 이름은 이름 앞붙이 없이 필드 이름 그대로(`st_fields!`) — 묶기 전 R 형식 파일·`state_c_tab` 과 같다.
// 덩이 여러 개에 걸친 것(GEO3 덩이 안의 `v9_vt`·`v9_vl`, MUAR·MSX 덩이)은 차례 때문에 `Msx::st_chunks` 에 남김.

impl Video<'_> {
    /// "VDP " 덩이
    fn st_vdp_chunk(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        v.chunk(*b"VDP ");
        self.vdp.st(v, "vdp");
        crate::st_fields!(v, self; vdp_busy_until, vdp_io_last);
    }
}

impl Media<'_> {
    /// "FDC "·"IDE "·"SPC "·"SCSI" 덩이 (디스크 이미지·`ide_io`·가상 하드는 저장하지 않음)
    fn st_chunks(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        v.chunk(*b"FDC ");
        self.fdc.st(v, "fdc");
        self.fdc765.st(v, "fdc765");
        v.chunk(*b"IDE ");
        self.ide.st(v, "ide");
        crate::st_fields!(v, self; beer_ppi, ide_word, gide_alt);
        v.chunk(*b"SPC ");
        self.spc.st(v, "spc");
        v.chunk(*b"SCSI");
        self.scsi.st(v, "scsi");
    }
}

impl MsxMusic {
    /// "OPLL" 덩이
    fn st_chunk(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        v.chunk(*b"OPLL");
        self.opll.st(v, "opll");
        crate::st_fields!(v, self; opll_acc, opll_prev, opll_last, opll_quiet);
    }
}

impl<O: IoObserver> Msx<'_, O> {
    /// 장치 덩이들 (상태 저장 — `state::visit`). 저장하지 않는 것: 믹서 음량(`vol_*` — 껍데기 설정, 9.0.23 도 "설정은 지금 것"),
    /// 기종 설정에서 오는 것(`cart_at`), 바깥에서 꽂는 것(`moon_rom`·`ide_io`·디스크 이미지), 기록 도구(`obs`).
    pub(crate) fn st_chunks(&mut self, v: &mut dyn crate::state::Visit) {
        use crate::state::Field;
        self.video.st_vdp_chunk(v);
        v.chunk(*b"V99 ");
        if let Some(v9) = self.video.v9.as_mut() {
            v9.st(v, "v9");
        }
        // Video9000 의 6Fh 래치 — 그 카트리지가 꽂힌 상태에서만 덩이를 둠 (Gfx9000·옛 상태 파일은 그대로)
        if let Some(v9) = self.video.v9.as_mut()
            && v9.v9000 != 0
        {
            v.chunk(*b"V9K ");
            crate::st_fields!(v, v9; v9000);
        }
        v.chunk(*b"GEO3");
        if let Some(g) = self.ext.geo3d.as_deref_mut() {
            g.st(v, "geo3d");
        }
        crate::st_fields!(v, self.video; v9_vt, v9_vl);
        v.chunk(*b"PSG0");
        self.sound.psg.st(v, "psg");
        // PSG1 = 9.0.23·옛 Rust 파일의 두 번째 PSG(`psg2`) 하나 자리. 칩은 이제 카트리지마다 있으므로(2026-11-28) 이 덩이는 그 칩 하나의 사본:
        // 주인 = Dual MSX PSG 가 꽂혀 있으면 그 칩, 아니면 PSG 가 든 첫 카트리지의 칩, 둘 다 없으면 비움(옛 파일의 값은 쓸 곳이 없어 버림).
        // 옛 파일·9.0.23 `.sta` 는 여기서만 값이 오고, 새 파일은 카트리지 칩이 아래 CART 덩이(`carts.N.psg`)에도 있어 같은 값으로 한 번 더 덮인다.
        v.chunk(*b"PSG1");
        if self.ext.dual.on {
            self.ext.dual.psg.st(v, "psg2");
        } else if let Some(c) = self.slots.carts.iter_mut().flatten().find(|c| c.mapper.has_psg()) {
            c.psg.st(v, "psg2");
        }
        v.chunk(*b"SN  ");
        self.ext.joyrex.sn.st(v, "sn");
        v.chunk(*b"RTC ");
        self.io.rtc.st(v, "rtc");
        self.media.st_chunks(v);
        // 테이프의 읽던 자리·모터 — 테이프가 끼워진 때만 덩이를 둠 (다른 때·옛 상태 파일은 그대로)
        if self.io.tape.loaded() {
            v.chunk(*b"TAPE");
            self.io.tape.st(v, "tape");
        }
        v.chunk(*b"CART");
        v.enter("carts");
        for (i, c) in self.slots.carts.iter_mut().enumerate() {
            if let Some(c) = c.as_mut() {
                let mut b = [0u8; 8];
                // 이름 번호: 슬롯 A·B = 0·1, 기종 내장 = 2~4 (R0.1.0 상태 파일과 같음), 늘어난 슬롯 2~7 = 12~17
                let ni = if i < 2 { i } else if i >= CART_SLOTS { 2 + (i - CART_SLOTS) } else { 10 + i };
                let name = crate::state::idx(ni, &mut b);
                c.st(v, name);
                // 그 카트리지의 MSX-AUDIO 자리 (2026-11-28 부터 `carts.N.msx_audio` — 칩 상태는 그 카트리지와 함께)
                if let Some(a) = self.ext.msx_audio.iter_mut().find(|a| a.opl_dev && a.slot == Some(i as u8)) {
                    v.enter(name);
                    a.st(v, "msx_audio");
                    v.leave();
                }
            }
        }
        v.leave();
        v.chunk(*b"NET ");
        self.ext.net.card.st(v, "net");
        self.ext.music.st_chunk(v);
        // OPL = 9.0.23·옛 Rust 파일의 MSX-AUDIO 한 대 자리 = 자리 0 (카트리지 것이면 CART 덩이의 `carts.N.msx_audio` 에도 있어 같은 값으로 한 번 더 덮임,
        // 옛 파일·9.0.23 `.sta` 는 여기서만 값이 와 자리 0 으로). 자리 1(둘째, 9.0.23 에 없음)은 카트리지 기록에만
        v.chunk(*b"OPL ");
        self.ext.msx_audio[0].st_opl(v);
        // OPM = 9.0.23·옛 Rust 파일의 본체 SFG 한 벌 자리. 칩은 이제 SFG 카트리지마다 있으므로(2026-11-28) 이 덩이는 첫 SFG 카트리지 칩의 사본
        // (새 파일은 CART 덩이의 `carts.N.sfg` 에도 있어 같은 값으로 한 번 더 덮임, 옛 파일·9.0.23 `.sta` 는 여기서만 값이 옴).
        // SFG 가 없으면 새 칩의 값을 적는다 — 옛 파일과 같은 길이·차례를 지키려고(읽을 때는 버림)
        v.chunk(*b"OPM ");
        let mut spare = crate::spcart::Sfg::new();
        let first = self.slots.carts.iter_mut().flatten().find(|c| c.mapper == Mapper::Sfg).map(|c| &mut c.sfg);
        first.unwrap_or(&mut spare).st_opm(v);
        self.ext.moon.st_chunk(v);
        v.chunk(*b"FMTD");
        if let Some(d) = self.ext.fmd.as_deref_mut() {
            d.st(v, "fmd");
        }
        v.chunk(*b"MVSN");
        if let Some(d) = self.ext.mm.mvs.as_deref_mut() {
            d.st(v, "mvs");
        }
        v.chunk(*b"MAKO");
        self.ext.makoto.st_flat(v); // Makoto 카트리지 객체 (이름은 옮기기 전과 같음: mk·mk_ram·mk_clk…)
        v.chunk(*b"MIDI");
        self.io.midi.st(v, "midi");
        v.chunk(*b"MUAR");
        // sfg_midi 도 OPM 과 같이: 첫 SFG 카트리지의 YM2148 사본, 없으면 새 UART 의 값
        let first = self.slots.carts.iter_mut().flatten().find(|c| c.mapper == Mapper::Sfg).map(|c| &mut c.sfg);
        first.unwrap_or(&mut spare).sfg_midi.st(v, "sfg_midi");
        // mm_midi = 옛 파일의 Music Module UART 한 벌 자리: MIDI 가 있는 첫 MSX-AUDIO 자리, 없으면 자리 0 (옛 파일은 여기로만 옴)
        let k = self.ext.msx_audio.iter().position(|a| a.mm_midi.present).unwrap_or(0);
        self.ext.msx_audio[k].mm_midi.st(v, "mm_midi");
        v.chunk(*b"PRN ");
        self.io.printer.st(v, "printer");
        v.chunk(*b"MSX ");
        self.sound.pcm.st(v, "pcm");
        self.sys.mapper.st(v, "mapper");
        self.sys.fw.st(v, "fw");
        self.io.tr.st(v, "tr");
        // 기록 이름·차례는 묶기 전(필드가 `Msx` 에 바로 있던 때)과 같음 — 묶음마다 끊어 방문
        crate::st_fields!(v, self.video; line_start, cur_line);
        crate::st_fields!(v, self; frame_start);
        crate::st_fields!(v, self.sys; ram_first);
        crate::st_fields!(v, self.io; s1985, sw_id, s1985_addr, s1985_ram, f4, f4_status);
        crate::st_fields!(v, self.sys; mat_on, mat_switch, mat_turbo, mat_dirty, mat_pattern, mat_c1, mat_c2, mat_addr, mat_sram);
        crate::st_fields!(v, self.io; ppi_c, kbd, row_reads, joy, mouse_port, mouse_btn, mouse_phase, mouse_pin, mouse_cx, mouse_cy, mouse_lx, mouse_ly, mouse_t);
        crate::st_fields!(v, self.media; fdc_kind, fdc_ps, fdc_ss, fdc_subslotted);
        crate::st_fields!(v, self.sys; dos2, dos2_bank);
        crate::st_fields!(v, self.media; ide_compat, chput_n, chput_sp, chput_ix, chput_iy);
        crate::st_fields!(v, self.ext.msx_audio[0]; opl_dev);
        crate::st_fields!(v, self.ext.moon; moon_dev);
        crate::st_fields!(v, self.ext.music; opll_dev);
        self.ext.joyrex.on.st(v, "joyrex"); // Joyrex 카트리지가 꽂혀 있는가 (이름·차례는 옮기기 전과 같음 — 9.0.23 COR `joyrex`)
        self.ext.dual.on.st(v, "dual_psg"); // Dual MSX PSG 카트리지가 꽂혀 있는가 (이름·차례는 옮기기 전과 같음 — 9.0.23 COR2 `dualpsg`)
        crate::st_fields!(v, self.io; kanji, kanji_hi_mask, kanji_a);
        crate::st_fields!(v, self.sys; free_block);
        crate::st_fields!(v, self.sound; audio, out_l, out_r, audio_n);
        // Y8960 — 카트리지가 꽂힌 기계에서만 덩이를 둠 (다른 기계·옛 상태 파일은 그대로)
        if self.y8960_on()
            && let Some(y) = self.ext.y8960.as_mut()
        {
            v.chunk(*b"Y896");
            y.st(v);
        }
        if self.io.av {
            self.io.av_reg.st(v, "av_reg"); // AV 포트 값 — AV 기종에서만 (다른 기종의 파일은 예전과 바이트까지 같음, 2026-12-12)
        }
    }
}

mod sndeng;
/// 세부 믹서: 칩마다 소리 줄
pub mod linemix;

/// 진단 칸이라 기계 비교(저장·불러오기 시험의 `{:?}`)에는 넣지 않는다 — 저장되지 않고, 켠 뒤 센 프레임만 다르다
impl core::fmt::Debug for GapWatch {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str("GapWatch")
    }
}


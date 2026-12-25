// made in Kim.T.W. 수정일 : 2026-12-25
//! 카트리지 — 9.0.23 `src/cart.c`(매퍼 추정·일반 롬 배치)·`msx.c` `msx_insert_cart`·`cart_block`·`cart_sram_bit`·`cart_flash`·
//! `mappers/*.inc`(`table.inc` 의 `cart_map`·`cart_reset`·`cart_write` 와 매퍼마다 `cw_`·`cm_`·`cr_`)·`memdev.inc`(칸 장치 자리) (D1·D4).
//!
//! - 롬(·플래시·RAM 버퍼)은 기계 영역의 이어진 8 KiB 블록 `first..first+banks8` (뱅크 → 블록 = `first + bank % banks8`, 9.0.23 `cart_block`).
//!   그 뒤에 매퍼가 쓰는 덧 블록: SRAM 32 KiB(4) · 플래시 ID 창(2) · Game Master 2 섞기 창(3) — [`Cart::arena_blocks`].
//! - 매퍼마다: 쓰기(레지스터·SRAM·RAM·플래시 — 바뀌면 칸 다시), 창 맞추기(슬롯 표), 리셋.
//!   SCC 레지스터 쓰기와 카트리지 DAC 는 기계가 소리 시각을 맞춘 뒤 하도록 [`WriteOut`] 로 돌려준다(9.0.23 `scc_catch_up`·`dac_push` 자리).
//! - 매퍼 46종 모두 (9.0.23 과 같은 번호 — SCSI·가상 디스크·네트워크·RS-232C·멀티미디어·FS-CA1 은 그 장치와 함께, [`Mapper::supported`]).

use crate::flash::{self, FlashChip, FlashType, IdPage};
use crate::mem::{DISCARD_BLOCK, FF_BLOCK, MemoryMap};
use crate::psg::Psg;
use crate::scc::Scc;

/// 매퍼 (9.0.23 `MapperType` 번호와 같은 값)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Mapper {
    Plain = 0,
    Konami,
    KonamiScc,
    Ascii8,
    Ascii16,
    FmPac,
    Dos2,
    SccPlus,
    Sunrise,
    Ascii8Sram,
    Ascii16Sram,
    MegaRam,
    Ram,
    Pac,
    RType,
    HarryFox,
    Nettou,
    EseRam,
    MfrScc,
    BeerIde,
    Gide,
    EseScc,
    Gouda,
    FsCa1,
    Sfg,
    Zemina80,
    Zemina90,
    Zemina126,
    CrossBlaim,
    LodeRunner,
    Quran,
    Vhd,
    MegaScsi,
    WaveScsi,
    MatraInk,
    Ascii16X,
    Yamanooto,
    GameMaster2,
    Neo8,
    Neo16,
    Net,
    MfrSccP,
    FrScc,
    Rs232,
    Hbi55,
    Mmedia,
    /// 9.0.23 에 없음(2026-12-06): 4000h~BFFFh 어디에 쓰든 그 8 KiB 창의 뱅크를 바꾸는 범용 매퍼 (openMSX `GenericKonami`·`8kB`)
    Generic8,
    /// 9.0.23 에 없음(2026-12-06): 4000h~7FFFh·8000h~BFFFh 에 쓰면 그 16 KiB 창의 뱅크를 바꾸는 범용 매퍼 (openMSX `16kB`)
    Generic16,
    /// 9.0.23 에 없음(2026-12-06): 일반 롬인데 남는 칸에도 되풀이해 보임 (openMSX `Mirrored`). 롬 DB 가 알려 준 롬만
    Mirrored,
    /// 9.0.23 에 없음(2026-12-06): MSX-Write — ASCII16 인데 6000h~7FFFh 전체를 받음 (6xxxh = 4000h 창, 7xxxh = 8000h 창)
    MsxWrite,
    /// 9.0.23 에 없음(2026-12-06): AlAlamiah 30-in-1 — 포트 00h 의 아래 5 비트가 32 KiB 묶음 (슬롯 전체에 되풀이)
    Multi30,
    /// 9.0.23 에 없음(2026-12-06): Zemina 25-in-1 — 0000h 에 쓴 값이 4000h 칸, 다음 칸은 번호가 하나씩 내려감
    Multi25,
    /// 9.0.23 에 없음(2026-12-25): HRA! Y8960 — 8 KiB 뱅크 4개(SCC 방식·RAM 모드), 뱅크 63 = SCC 레지스터. 소리 칩은 [`crate::y8960`]
    Y8960,
}

const ALL: [Mapper; 53] = {
    use Mapper::*;
    [
        Plain, Konami, KonamiScc, Ascii8, Ascii16, FmPac, Dos2, SccPlus, Sunrise, Ascii8Sram, Ascii16Sram, MegaRam, Ram, Pac, RType, HarryFox, Nettou,
        EseRam, MfrScc, BeerIde, Gide, EseScc, Gouda, FsCa1, Sfg, Zemina80, Zemina90, Zemina126, CrossBlaim, LodeRunner, Quran, Vhd, MegaScsi,
        WaveScsi, MatraInk, Ascii16X, Yamanooto, GameMaster2, Neo8, Neo16, Net, MfrSccP, FrScc, Rs232, Hbi55, Mmedia, Generic8, Generic16, Mirrored,
        MsxWrite, Multi30, Multi25, Y8960,
    ]
};

impl Mapper {
    /// 9.0.23 번호(`CARTMAP=`)에서 (아직 없는 매퍼도 — [`Mapper::supported`] 로 확인)
    pub fn from_number(n: u32) -> Option<Self> {
        ALL.get(n as usize).copied()
    }
    /// 이 판이 다루는 매퍼인가 — 46종 모두 (3차 B2: FS-CA1 도 켬. 매퍼 추적이 C 기준과 같음 `tools\d4\c_trace_one.sh 23`,
    /// Y8950 은 특수 카트리지 46 이 [`crate::msx::Msx`] 의 MSX-AUDIO 를 켠다. Vhd 는 가상 디스크 `vhd.rs`)
    pub fn supported(self) -> bool {
        true
    }
    /// 9.0.23 `cart_mapper_name`
    pub fn name(self) -> &'static str {
        use Mapper::*;
        match self {
            Plain => "Plain",
            Konami => "Konami",
            KonamiScc => "KonamiSCC",
            Ascii8 => "ASCII8",
            Ascii16 => "ASCII16",
            FmPac => "FM-PAC",
            Dos2 => "MSX-DOS2",
            SccPlus => "SCC-I",
            Sunrise => "SunriseIDE",
            Vhd => "X86MSX VHD",
            Zemina80 => "Zemina80in1",
            Zemina90 => "Zemina90in1",
            Zemina126 => "Zemina126in1",
            CrossBlaim => "CrossBlaim",
            LodeRunner => "SuperLodeRunner",
            Quran => "AlQuran",
            Ascii8Sram => "ASCII8+SRAM",
            Ascii16Sram => "ASCII16+SRAM",
            MegaRam => "MegaRAM",
            Ram => "RAM",
            Pac => "PAC",
            RType => "R-Type",
            HarryFox => "HarryFox",
            Nettou => "NettouYakyuu",
            EseRam => "Ese-RAM",
            MfrScc => "MegaFlashROM SCC",
            BeerIde => "Beer IDE",
            Net => "Network",
            Hbi55 => "HBI-55",
            Rs232 => "RS-232C",
            Mmedia => "X86 Multimedia",
            FrScc => "Flash-ROM SCC",
            MfrSccP => "MegaFlashROM SCC+",
            Gide => "GIDE",
            EseScc => "Ese-SCC",
            Gouda => "Gouda SCSI",
            Sfg => "Yamaha SFG",
            FsCa1 => "FS-CA1",
            MegaScsi => "MEGA-SCSI",
            WaveScsi => "WAVE-SCSI",
            MatraInk => "MatraInk",
            Ascii16X => "ASCII16-X",
            Yamanooto => "Yamanooto",
            GameMaster2 => "GameMaster2",
            Neo8 => "NEO-8",
            Neo16 => "NEO-16",
            Generic8 => "Generic8K",
            Generic16 => "Generic16K",
            Mirrored => "Mirrored",
            MsxWrite => "MSXWrite",
            Multi30 => "AlAlamiah30",
            Multi25 => "Zemina25in1",
            Y8960 => "Y8960",
        }
    }
    /// SCC 음원이 있는 매퍼 (9.0.23 `CART_HAS_SCC`)
    pub fn has_scc(self) -> bool {
        use Mapper::*;
        matches!(self, KonamiScc | MfrSccP | FrScc | SccPlus | MfrScc | EseScc | WaveScsi | Yamanooto)
    }
    /// 카트리지 안에 AY PSG(포트 10h·11h 쓰기)가 있는 매퍼 — Yamanooto 보조 PSG·MFR SCC+ 내장 PSG (9.0.23 `psg2_on` 의 카트리지 쪽).
    /// 칩은 그 카트리지의 [`Cart::psg`] (카트리지마다 독립, 2026-11-28)
    pub fn has_psg(self) -> bool {
        matches!(self, Mapper::Yamanooto | Mapper::MfrSccP)
    }
    /// 플래시 칩 (9.0.23 `cart_flash_type`)
    pub fn flash(self) -> FlashType {
        match self {
            Mapper::MfrScc | Mapper::MatraInk => FlashType::Am29f040,
            Mapper::Yamanooto => FlashType::S29gl064n,
            Mapper::Ascii16X => FlashType::S29gl064s,
            Mapper::MfrSccP => FlashType::M29w800db,
            Mapper::FrScc => FlashType::M29w128,
            _ => FlashType::None,
        }
    }
    fn has_sram(self) -> bool {
        matches!(self, Mapper::Ascii8Sram | Mapper::Ascii16Sram | Mapper::FmPac | Mapper::Pac | Mapper::GameMaster2 | Mapper::FsCa1)
    }
}

/// 자동 판별 결과: 다루는 매퍼, 또는 9.0.23 이 고를 아직 없는 매퍼의 이름.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guess {
    Known(Mapper),
    /// 9.0.23 은 이 매퍼를 고름 (뒤 단계에서)
    NotYet(&'static str),
}

/// 롬 버퍼 크기 = 플래시 칩 크기 이상 (모자란 곳은 FFh = 지운 상태) — 9.0.23 `msx_cart_alloc_size`
pub fn buffer_size(mapper: Mapper, file_size: usize) -> usize {
    file_size.max(flash::chip_size(mapper.flash()) as usize)
}

/// 9.0.23 `msx_insert_cart` 의 크기 검사 (2 MiB, MegaRAM·ASCII16 4 MiB, 큰 플래시·NEO 16 MiB)
pub fn size_ok(mapper: Mapper, size: usize) -> bool {
    const MAX: usize = 2 << 20;
    size != 0
        && (size <= MAX
            || (matches!(mapper, Mapper::MegaRam | Mapper::Ascii16) && size <= 2 * MAX)
            || (matches!(mapper, Mapper::Ascii16X | Mapper::Yamanooto | Mapper::Neo8 | Mapper::Neo16 | Mapper::FrScc) && size <= 16 << 20))
}

/// SCC 레지스터 쓰기 (기계가 소리 시각을 맞춘 뒤 적용)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SccWrite {
    Normal(u8, u8),
    Plus(u8, u8),
}

/// 카트리지 쓰기 결과
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct WriteOut {
    /// 창을 다시 맞출 것 (9.0.23 `cw_` 가 1)
    pub remap: bool,
    pub scc: Option<SccWrite>,
    /// 카트리지 DAC 값 (9.0.23 `dac_push`)
    pub dac: Option<u8>,
    /// MEGA-SCSI·WAVE-SCSI: SPC 창 쓰기 (주소, 값) — 기계가 MB89352 에 전한다 (9.0.23 `spc_mem_write`)
    pub spc: Option<(u16, u8)>,
}

fn has_ab(d: &[u8], off: usize) -> bool {
    off + 1 < d.len() && d[off] == b'A' && d[off + 1] == b'B'
}

/// 일반 롬의 첫 칸 번호 (9.0.23 `cart_plain_base`: "AB" 머리의 INIT·TEXT·STATEMENT·DEVICE 주소 쪽에 맞춤)
pub fn plain_base(d: &[u8]) -> u8 {
    let size = d.len();
    let pages = size.div_ceil(0x4000).min(4);
    for pass in 0..2 {
        for fits in [true, false] {
            for p in 0..pages {
                if !has_ab(d, p * 0x4000) || p * 0x4000 + 16 > size {
                    continue;
                }
                if pass == 0 && d[p * 0x4000 + 10..p * 0x4000 + 16].iter().any(|&b| b != 0) {
                    continue; // 예약 칸이 0 인 깨끗한 머리 먼저
                }
                let h = &d[p * 0x4000..];
                let mut t: i32 = -1;
                for o in [2usize, 8, 4, 6] {
                    let a = u16::from_le_bytes([h[o], h[o + 1]]);
                    if a != 0 {
                        t = i32::from(a >> 14);
                        break;
                    }
                }
                if t < 0 {
                    t = 1;
                }
                let base = t - p as i32;
                if base < 0 || base + pages as i32 > 4 {
                    continue;
                }
                if fits && !(base >= 1 && base + pages as i32 <= 3) {
                    continue; // 이번 차례는 0x4000~0xBFFF 에 들어가는 것만
                }
                if size <= 0x2000 {
                    return if base == 0 { 2 } else { (base * 2) as u8 };
                }
                return (base * 2) as u8;
            }
        }
    }
    if size <= 0x8000 && !has_ab(d, 0) && has_ab(d, 0x4000) {
        return 0;
    }
    if size > 0x8000 && has_ab(d, 0x4000) && !has_ab(d, 0) {
        return 0;
    }
    if size <= 0x8000 || has_ab(d, 0) { 2 } else { 0 }
}

/// 매퍼 추정 (9.0.23 `cart_guess_mapper` — "LD (nnnn),A" 목적지 주소 세기). 플래시 자동 인식은 9.0.23 기본(켜짐)대로.
pub fn guess(d: &[u8]) -> Guess {
    use Guess::Known;
    let size = d.len();
    let len = size;
    if len >= 0x18 && &d[0x10..0x18] == b"ROM_NEO8" {
        return Known(Mapper::Neo8);
    }
    if len >= 0x18 && &d[0x10..0x18] == b"ROM_NE16" {
        return Known(Mapper::Neo16);
    }
    if len >= 0x18 && &d[0x10..0x18] == b"ASCII16X" {
        return Known(Mapper::Ascii16X);
    }
    if len >= 0x17 && &d[0x10..0x17] == b"ROM_YAM" {
        return Known(Mapper::Yamanooto);
    }
    let lda = |f: &mut dyn FnMut(u16)| {
        for i in 0..len.saturating_sub(2) {
            if d[i] == 0x32 {
                f(u16::from_le_bytes([d[i + 1], d[i + 2]]));
            }
        }
    };
    if size > (2 << 20) && size <= (16 << 20) {
        let (mut w6, mut w7, mut w68, mut wk) = (0, 0, 0, 0);
        lda(&mut |a| match a {
            0x6000 => w6 += 1,
            0x7000 => w7 += 1,
            0x6800 | 0x7800 => w68 += 1,
            0x5000 | 0x9000 | 0xB000 => wk += 1,
            _ => {}
        });
        if w6 + w7 >= 8 && w6 + w7 >= 8 * w68 && 4 * wk < w6 + w7 {
            return Known(Mapper::Ascii16X);
        }
    }
    if size > (2 << 20) && size <= (16 << 20) {
        return Known(Mapper::Yamanooto);
    }
    if (256 << 10..=2 << 20).contains(&size) {
        let n = len.min(0x10000);
        if d[..n].windows(7).any(|w| w == b"DSK2ROM") {
            // 9.0.23 과 다름(2026-12-05 결정): DSK2ROM 은 두 가지 — 첫 16 KiB 가 5000h·7000h 에 쓰면 Yamanooto,
            // 5000h 없이 6800h 에 쓰면 ASCII8 (Zakil Wood Remake·Kitten 2 등)
            let (mut w50, mut w68) = (false, false);
            for w in d[..0x4000].windows(3).filter(|w| w[0] == 0x32) {
                match u16::from_le_bytes([w[1], w[2]]) {
                    0x5000 => w50 = true,
                    0x6800 => w68 = true,
                    _ => {}
                }
            }
            return Known(if w68 && !w50 { Mapper::Ascii8 } else { Mapper::Yamanooto });
        }
    }
    if size <= 0x8000 {
        return Known(Mapper::Plain);
    }
    if size <= 0xC000 && (has_ab(d, 0x4000) || !has_ab(d, 0)) {
        return Known(Mapper::Plain);
    }
    if size == 0x10000 && has_ab(d, 0x4000) && !has_ab(d, 0) {
        return Known(Mapper::Plain);
    }
    const ALAMIAH: [u8; 16] = [0xB0, 0x90, 0x70, 0x50, 0x14, 0x80, 0x44, 0x80, 0x76, 0x80, 0x94, 0x80, 0x74, 0x7C, 0x8A, 0x7C];
    if size == 1 << 20 && len >= 0x4004 && d[..16] == ALAMIAH && d[0x4000..0x4004] == [b'A', b'B', 0x7E, 0x40] {
        return Known(Mapper::KonamiScc);
    }
    let (mut k, mut ks, mut a8, mut a16, mut k8, mut ka, mut s9, mut sb, mut s5, mut s7) = (0i32, 0i32, 0i32, 0i32, 0, 0, 0, 0, 0i32, 0);
    lda(&mut |a| match a {
        0x5000 => {
            ks += 1;
            s5 += 1;
        }
        0x9000 => {
            ks += 1;
            s9 += 1;
        }
        0xB000 => {
            ks += 1;
            sb += 1;
        }
        0x4000 => k += 1,
        0x8000 => {
            k += 1;
            k8 += 1;
        }
        0xA000 => {
            k += 1;
            ka += 1;
        }
        0x6800 | 0x7800 => a8 += 1,
        0x6000 => {
            k += 1;
            a8 += 1;
            a16 += 1;
        }
        0x7000 => {
            ks += 1;
            s7 += 1;
            a8 += 1;
            a16 += 1;
        }
        0x77FF => a16 += 1,
        _ => {}
    });
    if size == 2 << 20 && s7 > 0 && s9 > 0 && sb > 0 && s5 == 0 {
        return Known(Mapper::Yamanooto);
    }
    if k8 == 0 || ka == 0 {
        k = 0; // Konami 뱅크는 8000 과 A000 둘 다 씀
    }
    if s9 == 0 && sb == 0 {
        ks = 0;
    }
    if k == 0 && ks == 0 && a8 == 0 && a16 == 0 {
        return Known(if size <= 0x10000 { Mapper::Plain } else { Mapper::Ascii16 });
    }
    if size >= 1 << 20 && a16 >= 8 && (a8 - a16) * 3 < a16 && (s5 + s9 + sb) < 2 * a16 {
        return Known(Mapper::Ascii16);
    }
    let (mut best, mut bestv) = (Mapper::Ascii8, a8);
    if a16 >= bestv && a16 > 0 {
        best = Mapper::Ascii16;
        bestv = a16;
    }
    if k > bestv {
        best = Mapper::Konami;
        bestv = k;
    }
    if ks > bestv {
        best = Mapper::KonamiScc;
    }
    Known(best)
}

/// 꽂힌 카트리지 (9.0.23 `Cartridge` 중 다루는 매퍼가 쓰는 칸).
#[derive(Debug, Clone)]
pub struct Cart {
    pub mapper: Mapper,
    pub bank: [u8; 4],
    /// 롬 8 KiB 블록 수 (9.0.23 `banks8`)
    pub banks8: u16,
    /// 롬 첫 블록 (영역 번호)
    pub first: u16,
    /// 일반 롬의 첫 칸 (9.0.23 `plain_base`)
    pub plain_base: u8,
    /// 롬 버퍼 크기 (바이트)
    pub size: u32,
    /// 꽂힌 기본 슬롯·확장 슬롯
    pub slot: usize,
    pub sub: usize,
    /// 기종 내장 자리 (9.0.23 `n >= MSX_INT_CART` — 내장 PAC 은 4000~7FFF 만)
    pub internal: bool,
    pub scc: Scc,
    /// 카트리지 안 AY PSG (포트 10h·11h, [`Mapper::has_psg`] 인 매퍼만 씀). 모든 카트리지는 독립된 공간이라(2026-11-28) 둘 꽂으면 칩도 둘,
    /// 뽑으면 칩 상태도 같이 사라짐. 꽂을 때·기계 리셋 때 리셋하고, 소리는 그 카트리지의 믹서 채널(YAMANOOTO·MFRSCC)로
    pub psg: Psg,
    /// Yamaha SFG 카트리지의 칩(YM2151/YM2164 + YM2148 MIDI UART, [`Mapper::Sfg`] 만 씀). 카트리지마다 독립(2026-11-28): 꽂으면 새 칩,
    /// 뽑으면 함께 사라짐, 둘 꽂으면 둘. 소리는 OPP 채널로
    pub sfg: crate::spcart::Sfg,
    /// Y8960: RAM 모드 (4XFBh)
    pub y8_ram: bool,
    /// SRAM 32 KiB 첫 블록 / 플래시 ID 창 2 블록 / Game Master 2 섞기 창 3 블록 (없으면 0)
    pub sram_first: u16,
    pub id_first: u16,
    pub mix_first: u16,
    /// ASCII8 SRAM 크기 KiB (0 = 8)
    pub sram_kb: u8,
    pub sram_key: [u8; 2],
    pub sram_on: bool,
    /// SCC-I 모드 레지스터 (BFFEh)
    pub scc_mode: u8,
    /// MegaRAM 쓰기 모드 (IN 8Eh)
    pub mram_we: bool,
    /// ESE-SCC 4000~7FFF 쓰기 허용
    pub ese_we: bool,
    /// ASCII16-X·Yamanooto·NEO·Flash-ROM SCC 넓은 뱅크
    pub xbank: [u16; 6],
    pub flash: FlashChip,
    pub y_en: u8,
    pub y_cfg: u8,
    pub y_off: u8,
    pub y_raw: [u8; 4],
    pub y_fsm: u8,
    /// Sunrise IDE: 제어 레지스터(비트 0 = IDE 레지스터 켜기), 데이터 포트 위 바이트
    pub ide_ctl: u8,
    pub ide_hi: u8,
    pub mp_cfg: u8,
    pub mp_off: u8,
    pub mp_sub: u8,
    pub mp_bank: [[u8; 4]; 4],
    pub mp_sccb: [u8; 4],
    /// Sony HBI-55: 자기 i8255 레지스터 (A, B, C 래치, 제어) — 9.0.23 `ppi[4]`
    pub ppi: [u8; 4],
    /// Sony HBI-55: 배터리 SRAM 4 KiB (2 KiB 두 개) — 9.0.23 `sram[0..4095]`. 다른 매퍼는 안 씀(상태에도 안 적음)
    pub hbi_sram: [u8; 4096],
    /// Sony HBI-55: SRAM 이 바뀜 (셸이 파일로 저장하고 지움 — 9.0.23 `sram_dirty`)
    pub hbi_dirty: bool,
    /// MEGA-SCSI·WAVE-SCSI: SRAM(롬 버퍼 = 카트리지 메모리)이 바뀜 (셸이 파일로 저장하고 지움 — 9.0.23 `sram_dirty`). 상태에는 안 적음
    pub sram_dirty: bool,
    /// 플래시: 바뀐 8 KiB 조각 표시 (9.0.23 `fl_dirty` — `.flash` 저장용, 칩 최대 16 MiB 는 2048 조각이라 256 바이트 = 조각 2048 비트). 상태에는 안 적음
    pub fl_dirty: [u8; 256],
    /// RS-232C 카트리지: 8251·8253 상태 (9.0.23 `Cartridge::rs`). 다른 매퍼는 안 씀(상태에도 안 적음)
    pub rs: crate::rs232::Rs232,
}

impl Cart {
    /// 이 매퍼 + 파일 `file_size` 바이트에 필요한 영역 블록 수 (롬 버퍼 + 덧 블록)
    pub fn arena_blocks(mapper: Mapper, file_size: usize) -> usize {
        buffer_size(mapper, file_size).div_ceil(8192) + Self::extra_blocks(mapper)
    }
    /// 매퍼 덧 블록 수 (SRAM 4 · 플래시 ID 창 2 · Game Master 2 섞기 창 3 · 네트워크 카트리지 RAM 사본 1)
    pub fn extra_blocks(mapper: Mapper) -> usize {
        (if mapper.has_sram() { 4 } else { 0 })
            + (if mapper.flash() != FlashType::None { 2 } else { 0 })
            + (if mapper == Mapper::GameMaster2 { 3 } else if mapper == Mapper::FsCa1 { 2 } else { 0 })
            + (if mapper == Mapper::Net { 1 } else { 0 })
    }

    /// 영역 블록 `first..` 에 롬 버퍼(`size` 바이트, 이미 옮겨 둠)가 있는 카트리지 (9.0.23 `msx_insert_cart`).
    /// 덧 블록(SRAM 0·ID 창)도 여기서 채운다. 리셋·창 맞추기는 부르는 쪽이 [`Cart::reset`]·[`Cart::map`].
    pub fn new(mapper: Mapper, mem: &mut MemoryMap<'_>, first: u16, size: usize, slot: usize, sub: usize) -> Self {
        let banks8 = size.div_ceil(8192) as u16;
        // SFG 는 롬이 0000h 부터 (9.0.23 3.4.1, blueMSX 와 같음)
        let plain_base = if mapper == Mapper::Sfg { 0 } else { plain_base(&mem.region_mut(first, usize::from(banks8))[..size]) };
        let mut next = first + banks8;
        let mut take = |n: u16| {
            let b = next;
            next += n;
            b
        };
        let sram_first = if mapper.has_sram() {
            take(4)
        } else if mapper == Mapper::Net {
            take(1) // UNAPI 롬 6000~7FFF 의 RAM 사본 (9.0.23 `c->sram`)
        } else {
            0
        };
        let id_first = if mapper.flash() != FlashType::None { take(2) } else { 0 };
        let mix_first = if mapper == Mapper::GameMaster2 {
            take(3)
        } else if mapper == Mapper::FsCa1 {
            take(2) // FS-CA1: 롬 4 KiB + SRAM 4 KiB 를 이어 붙인 8 KiB 블록 둘 (9.0.23 `ca1_mix`)
        } else {
            0
        };
        if sram_first != 0 {
            mem.region_mut(sram_first, if mapper == Mapper::Net { 1 } else { 4 }).fill(0);
        }
        if id_first != 0 {
            let (id, cfi) = flash::id_pages(mapper.flash());
            flash::fill_id_page(id, mem.block_mut(id_first));
            if let Some(c) = cfi {
                flash::fill_id_page(c, mem.block_mut(id_first + 1));
            }
        }
        let mut c = Self {
            mapper,
            bank: [0; 4],
            banks8,
            first,
            plain_base,
            size: size as u32,
            slot,
            sub,
            internal: false,
            scc: Scc::new(),
            psg: Psg::new(),
            sfg: crate::spcart::Sfg::new(),
            sram_first,
            id_first,
            mix_first,
            sram_kb: 0,
            sram_key: [0; 2],
            sram_on: false,
            scc_mode: 0,
            mram_we: false,
            ese_we: false,
            xbank: [0; 6],
            flash: FlashChip { kind: mapper.flash(), ..FlashChip::default() },
            y8_ram: false,
            y_en: 0,
            y_cfg: 0,
            y_off: 0,
            y_raw: [0; 4],
            y_fsm: 0,
            ide_ctl: 0,
            ide_hi: 0,
            mp_cfg: 0,
            mp_off: 0,
            mp_sub: 0,
            mp_bank: [[0; 4]; 4],
            mp_sccb: [0; 4],
            ppi: [0; 4],
            hbi_sram: [0; 4096],
            hbi_dirty: false,
            sram_dirty: false,
            fl_dirty: [0; 256],
            rs: crate::rs232::Rs232::new(),
        };
        c.reset();
        c
    }

    /// 기종 내장 PAC (9.0.23 `rg_pac`: 롬 없음, SRAM 8 KiB). `sram_first` = SRAM 4 블록.
    pub fn internal_pac(mem: &mut MemoryMap<'_>, sram_first: u16, slot: usize, sub: usize) -> Self {
        mem.region_mut(sram_first, 4).fill(0);
        let mut c = Self::new(Mapper::Plain, mem, FF_BLOCK, 8192, slot, sub);
        c.mapper = Mapper::Pac;
        c.sram_first = sram_first;
        c.internal = true;
        c.plain_base = 0;
        c.reset();
        c
    }

    fn block(&self, bank8: u32) -> u16 {
        self.first + (bank8 % u32::from(self.banks8.max(1))) as u16
    }
    fn data<'m>(&self, mem: &'m mut MemoryMap<'_>) -> &'m mut [u8] {
        let n = usize::from(self.banks8);
        &mut mem.region_mut(self.first, n)[..self.size as usize]
    }
    /// 카트리지 롬 버퍼(= 플래시·Ese 메모리) 전체 (영속 저장용 — [`crate::persist`])
    pub fn rom_bytes<'m>(&self, mem: &'m MemoryMap<'_>) -> &'m [u8] {
        &mem.region(self.first, usize::from(self.banks8))[..self.size as usize]
    }
    pub fn rom_bytes_mut<'m>(&self, mem: &'m mut MemoryMap<'_>) -> &'m mut [u8] {
        self.data(mem)
    }
    /// 매퍼의 SRAM 32 KiB 자리 (4 블록, SRAM 이 없는 매퍼는 빈 조각)
    pub fn sram_bytes<'m>(&self, mem: &'m MemoryMap<'_>) -> &'m [u8] {
        if self.sram_first == 0 { &[] } else { mem.region(self.sram_first, 4) }
    }
    pub fn sram_bytes_mut<'m>(&self, mem: &'m mut MemoryMap<'_>) -> &'m mut [u8] {
        if self.sram_first == 0 { &mut [] } else { mem.region_mut(self.sram_first, 4) }
    }
    /// 뱅크 `bank8` 블록의 한 바이트에 쓰기 (SCC-I RAM·MegaRAM·ESE)
    fn poke(&self, mem: &mut MemoryMap<'_>, bank8: u32, a: u16, v: u8) {
        mem.block_mut(self.block(bank8))[usize::from(a & 0x1FFF)] = v;
    }
    fn sram_poke(&mut self, mem: &mut MemoryMap<'_>, off: usize, v: u8) {
        mem.block_mut(self.sram_first + (off / 8192) as u16)[off % 8192] = v;
        self.sram_dirty = self.mapper != Mapper::Net || self.sram_dirty; // 네트워크 카트리지의 RAM 사본은 저장 대상이 아님
    }
    /// ASCII16+SRAM 에서 `b` 가 SRAM 을 고르는 값인가. 10h 는 ROM 크기와 상관없이 SRAM (openMSX RomAscii16_2 — 128 KiB 롬은 크기 비트가 8 이라 놓쳤음)
    fn ascii16_sram_sel(&self, b: u32) -> bool {
        b == 0x10 || b & self.sram_bit() != 0
    }
    /// SRAM 고르는 비트 (9.0.23 `cart_sram_bit`)
    fn sram_bit(&self) -> u32 {
        let n = if self.mapper == Mapper::Ascii16Sram { self.size.div_ceil(16384) } else { u32::from(self.banks8) };
        let mut b = 1;
        while b < n {
            b <<= 1;
        }
        b
    }
    /// 32 KiB ASCII8 SRAM 의 8 KiB 칸 (9.0.23 `sram_off8`)
    fn sram_off8(&self, bank: u32) -> u32 {
        if self.sram_kb == 32 { (bank & 3) * 8192 } else { 0 }
    }
    fn flash_write(&mut self, mem: &mut MemoryMap<'_>, fa: u32, v: u8) -> bool {
        let mut f = self.flash;
        let r = f.write(self.data(mem), fa, v);
        if let Some((off, len)) = f.take_touch() {
            // 9.0.23 flash.c `mark`: 칩이 바뀌면 저장 대기, 조각 표시 칩이면 바뀐 8 KiB 조각마다 비트
            self.sram_dirty = true;
            if flash::marks_fragments(f.kind) {
                let mut k = off >> 13;
                while k <= (off + len - 1) >> 13 && (k >> 3) < 256 {
                    self.fl_dirty[(k >> 3) as usize] |= 1 << (k & 7);
                    k += 1;
                }
            }
        }
        self.flash = f;
        r
    }
    fn id_block(&self) -> Option<u16> {
        self.flash.id_page().map(|p| if matches!(p, IdPage::CfiN | IdPage::CfiS) && flash::id_pages(self.flash.kind).1 == Some(p) { self.id_first + 1 } else { self.id_first })
    }

    // ------------------------------------------------------------ 리셋
    fn cr_default(&mut self) {
        self.bank = [0; 4];
        self.ide_ctl = 0;
        self.mram_we = false;
        self.sram_on = false;
        self.sram_key = [0; 2];
        self.flash.reset();
    }
    fn cr_scc_family(&mut self) {
        self.bank = [0, 1, 2, 3];
        self.scc_mode = 0;
        self.ese_we = false;
        self.sram_on = false;
        self.sram_key[0] = 0;
        self.flash.reset();
    }

    /// 9.0.23 `cart_reset` (창 맞추기 빼고): SCC 끔 + 매퍼별 처음 값
    pub fn reset(&mut self) {
        use Mapper::*;
        if self.mapper.has_scc() {
            self.scc.reset();
        }
        match self.mapper {
            Konami | KonamiScc | SccPlus | MfrScc | EseScc | WaveScsi => self.cr_scc_family(),
            Ascii16X => {
                self.xbank[0] = 0;
                self.xbank[1] = 1;
                self.flash.reset();
            }
            MfrSccP => {
                self.cr_scc_family();
                self.mp_cfg = 0;
                self.mp_off = 0;
                self.mp_sub = 0;
                self.mp_bank = [[0, 1, 2, 3]; 4];
                self.mp_sccb = [0, 1, 2, 3];
            }
            FrScc => {
                self.cr_scc_family();
                self.xbank[..4].copy_from_slice(&[0, 1, 2, 3]);
                self.xbank[4] = 0;
                self.y_en = 0;
                self.y_cfg = 0;
            }
            Neo8 | Neo16 => self.xbank = [0; 6],
            FsCa1 => {
                self.cr_default();
                self.scc_mode = 0; // 9.0.23 cr_fsca1: 7FFFh 비트 0 = 포트 C0h·C1h 켜기, 리셋하면 꺼짐
            }
            Yamanooto => {
                self.xbank[..4].copy_from_slice(&[0, 1, 2, 3]);
                self.y_raw = [0, 1, 2, 3];
                self.y_en = 0;
                self.y_cfg = 0;
                self.y_off = 0;
                self.y_fsm = 0;
                self.scc_mode = 0;
                self.flash.reset();
                self.scc.set_stereo(); // 4.0.131: scc_reset 뒤 채널별 좌우 배치 다시
            }
            Ascii16 | MsxWrite | CrossBlaim | LodeRunner | Ascii16Sram | FmPac | Dos2 | Sunrise | Pac | Vhd => {
                self.cr_default();
                self.bank = [0, 1, 0, 1];
                if self.mapper == Ascii16 {
                    self.xbank[..2].fill(0);
                }
            }
            Multi30 | Multi25 => {
                self.cr_default();
                // 25-in-1 은 켤 때 마지막 묶음 (4000h = 63)
                self.bank = [if self.mapper == Multi25 { 0x3F } else { 0 }, 0, 0, 0];
            }
            Generic8 | Generic16 => {
                self.cr_default();
                self.bank = [0, 1, 2, 3];
            }
            RType => {
                self.cr_default();
                self.bank = [0x2E, 0x2F, 0, 1];
            }
            HarryFox | GameMaster2 => {
                self.cr_default();
                self.bank = [0, 1, 2, 3];
            }
            Zemina90 | Zemina126 => {
                self.cr_default();
                self.bank = [0, 1, 0, 1];
            }
            Y8960 => {
                self.cr_default();
                self.bank = [0, 1, 2, 3];
                self.y8_ram = false;
            }
            _ => self.cr_default(),
        }
    }

    /// 네트워크 카트리지: 리셋 때 6000h~7FFFh 를 롬 사본으로 되돌린다 (9.0.23 `cart_reset` 의 `MAPPER_NET` — 이전 EXTBIO 후크 사본을 지움). 다른 매퍼는 아무 일 없음
    pub fn reset_ram(&self, mem: &mut MemoryMap<'_>) {
        if self.mapper == Mapper::Net && self.banks8 >= 2 {
            mem.copy_bytes(self.block(1), 0, self.sram_first, 0, 8192);
        }
    }

    // ------------------------------------------------------------ 창 맞추기
    /// 9.0.23 `cart_map`: 슬롯의 8 칸을 비우고 매퍼대로 채움 (Game Master 2 는 SRAM 을 섞기 창에 옮기므로 `mem` 을 고침)
    pub fn map(&self, mem: &mut MemoryMap<'_>) {
        use Mapper::*;
        let (s, q) = (self.slot, self.sub);
        if self.internal && self.mapper == Pac {
            // 내장 PAC: 4000~7FFF 만 (같은 서브슬롯의 다른 롬은 그대로)
            mem.slot_rd[s][q][2] = if self.sram_on { self.sram_first } else { FF_BLOCK };
            mem.slot_rd[s][q][3] = FF_BLOCK;
            return;
        }
        for b in 0..8 {
            mem.slot_rd[s][q][b] = FF_BLOCK;
            mem.slot_wr[s][q][b] = DISCARD_BLOCK;
        }
        if self.mapper == Y8960 {
            // 뱅크 0~31 = SRAM(32~62 는 0~30 의 거울), 63 = SCC 레지스터(메모리 없음). 쓰기는 매퍼가 직접 함
            for w in 0..4 {
                let b = self.bank[w];
                mem.slot_rd[s][q][w + 2] = if b == crate::y8960::SCC_BANK { FF_BLOCK } else { self.first + u16::from(b & 31) };
            }
            return;
        }
        let id = self.id_block();
        let rd = |mem: &mut MemoryMap<'_>, b: usize, blk: u16| mem.slot_rd[s][q][b] = blk;
        match self.mapper {
            Plain | Mirrored | Sfg | Hbi55 | Rs232 | Mmedia => {
                // 9.0.23 cm_plain (HBI-55·X86 Multimedia 도 cm_plain: 메모리 창 없음이라 롬이 없으면 안 보임, 있으면 일반 롬처럼)
                let blocks = u32::from(self.banks8);
                let base = usize::from(self.plain_base);
                if blocks == 1 && base == 2 && self.mapper != Mirrored {
                    mem.slot_rd[s][q][..4].fill(self.first); // 8 KiB: 0x0000~0x7FFF 에 반복
                    return;
                }
                for k in 0..blocks as usize {
                    if base + k >= 8 {
                        break;
                    }
                    rd(mem, base + k, self.first + k as u16);
                }
                if blocks == 2 && base == 0 {
                    for k in 0..2 {
                        rd(mem, 2 + k, self.first + k as u16); // 16 KiB 롬이 0x0000 쪽이면 0x4000 에도 거울
                    }
                }
                // Mirrored: 남는 칸에도 되풀이 (0000h·C000h 쪽에서 자기 자료를 읽는 롬)
                if self.mapper == Mirrored && matches!(blocks, 1 | 2 | 4) {
                    let n = blocks as usize;
                    for b in 0..8 {
                        if !(base..base + n).contains(&b) {
                            rd(mem, b, self.first + ((b + 8 - base) % n) as u16);
                        }
                    }
                }
            }
            // 2 MiB 를 넘는 ASCII16: 8 KiB 번호가 한 바이트를 넘으므로 16 KiB 번호를 xbank 에
            Ascii16 if self.size > 2 << 20 => {
                for b in 0..4 {
                    rd(mem, 2 + b, self.block(u32::from(self.xbank[b / 2]) * 2 + (b as u32 & 1)));
                }
            }
            // 실제 Konami 카트리지처럼 0000h~3FFFh = 4000h~7FFFh, C000h~FFFFh = 8000h~BFFFh 의 거울 (9.0.23 에 없음, 2026-12-06)
            Konami => {
                for b in 0..8usize {
                    let i = if b < 2 { b } else if b >= 6 { b - 4 } else { b - 2 };
                    rd(mem, b, self.block(u32::from(self.bank[i])));
                }
            }
            Multi30 => {
                for b in 0..8 {
                    rd(mem, b, self.block(u32::from(self.bank[0]) * 4 + (b as u32 & 3)));
                }
            }
            Multi25 => {
                // 0000h~3FFFh 는 마지막 8 KiB 고정
                rd(mem, 0, self.block(u32::from(self.banks8) - 1));
                rd(mem, 1, self.block(u32::from(self.banks8) - 1));
                for b in 2..8 {
                    rd(mem, b, self.block(u32::from(self.bank[0].wrapping_sub((b as u8 - 2) & 3))));
                }
            }
            Ascii8Sram | Ascii16Sram => {
                let bit = self.sram_bit();
                for i in 0..4 {
                    let b = if self.mapper == Ascii16Sram { u32::from(self.bank[i & 2] >> 1) } else { u32::from(self.bank[i]) };
                    let sel = if self.mapper == Ascii16Sram { self.ascii16_sram_sel(b) } else { b & bit != 0 };
                    let blk = if sel {
                        self.sram_first + if self.mapper == Ascii8Sram { (self.sram_off8(b) / 8192) as u16 } else { 0 }
                    } else {
                        self.block(u32::from(self.bank[i]))
                    };
                    rd(mem, 2 + i, blk);
                }
            }
            FmPac | Dos2 | Pac | Sunrise | Vhd => {
                // 9.0.23 cm_fmpac (FM-PAC·DOS2·Sunrise·PAC·VHD): 4000h~7FFFh 만, 16 KiB 뱅크
                rd(mem, 2, self.block(u32::from(self.bank[0])));
                rd(mem, 3, self.block(u32::from(self.bank[1])));
                if matches!(self.mapper, FmPac | Pac) && self.sram_on {
                    rd(mem, 2, self.sram_first);
                }
            }
            Ram => {
                // 위쪽에 붙임
                let blocks = (self.size / 8192).min(8) as usize;
                for k in 0..blocks {
                    let blk = self.first + k as u16;
                    mem.slot_rd[s][q][8 - blocks + k] = blk;
                    mem.slot_wr[s][q][8 - blocks + k] = blk;
                }
            }
            BeerIde | Gouda => {
                // 9.0.23 cm_beeride (Gouda SCSI 도 같은 매퍼 부품): 롬 16 KiB = 4000h~7FFFh (IDE 는 포트 30h~33h, SCSI 는 포트 34h~36h)
                rd(mem, 2, self.block(0));
                rd(mem, 3, self.block(1));
            }
            Net => {
                // 9.0.23 cm_beeride (NET): 롬 16 KiB = 4000h~7FFFh, 뒤쪽 8 KiB 는 RAM 사본 (롬이 8 KiB 이하면 롬 그대로)
                rd(mem, 2, self.block(0));
                rd(mem, 3, if self.banks8 >= 2 { self.sram_first } else { self.block(1) });
            }
            Gide => {} // 메모리 없음 (포트 64h~6Fh)
            MegaRam => {
                for i in 0..4 {
                    rd(mem, 2 + i, self.block(u32::from(self.bank[i])));
                }
            }
            EseRam => {
                for i in 0..4 {
                    rd(mem, 2 + i, self.block(u32::from(self.bank[i] & 0x7F)));
                }
            }
            MegaScsi => {
                // 9.0.23 cm_megascsi: 뱅크 0x40~0x7F 는 SPC (읽기는 기계가 가로챔 — 칸은 FFh)
                for i in 0..4 {
                    let blk = if self.bank[i] & 0xC0 == 0x40 { FF_BLOCK } else { self.block(u32::from(self.bank[i])) };
                    rd(mem, 2 + i, blk);
                }
            }
            MfrScc if id.is_some() => {
                for i in 0..4 {
                    rd(mem, 2 + i, id.unwrap_or(FF_BLOCK));
                }
            }
            MfrSccP => {
                let lin = self.mp_cfg & 0xC0 == 0x40;
                for b in 0..8 {
                    if !lin && !(2..=5).contains(&b) {
                        continue;
                    }
                    let fa = self.mfrp_flash_addr(b as u16 * 0x2000);
                    rd(mem, b, id.unwrap_or_else(|| self.block(fa >> 13)));
                }
            }
            FrScc => {
                for b in 2..6 {
                    let bank = (u32::from(self.xbank[b - 2]) + u32::from(self.xbank[4])) & 0x7FF;
                    rd(mem, b, id.unwrap_or_else(|| self.block(bank)));
                }
            }
            Ascii16X => {
                for b in 0..8 {
                    let sel = if (2..4).contains(&b) || b >= 6 { 0 } else { 1 };
                    rd(mem, b, id.unwrap_or_else(|| self.block(u32::from(self.xbank[sel]) * 2 + (b as u32 & 1))));
                }
            }
            Yamanooto => {
                for b in 0..8 {
                    let pg = if b < 2 {
                        b + 2
                    } else if b >= 6 {
                        b - 6
                    } else {
                        b - 2
                    };
                    let blk = if self.y_cfg & 4 != 0 { FF_BLOCK } else { id.unwrap_or_else(|| self.block(u32::from(self.xbank[pg]))) };
                    rd(mem, b, blk);
                }
            }
            MatraInk => {
                for b in 0..8 {
                    rd(mem, b, id.unwrap_or_else(|| self.block(b as u32)));
                }
            }
            Neo8 | Neo16 => {
                for b in 0..6 {
                    let sg = if self.mapper == Neo8 { u32::from(self.xbank[b]) } else { u32::from(self.xbank[b >> 1]) * 2 + (b as u32 & 1) };
                    if (u64::from(sg) + 1) * 8192 <= u64::from(self.size) {
                        rd(mem, b, self.first + sg as u16);
                    }
                }
            }
            FsCa1 => {
                // 9.0.23 cm_fsca1: 32 KiB 창을 슬롯 전체에 반복. 뱅크 0 이면 x3000~x3FFF 자리(8 KiB 블록 둘의 뒤쪽 절반)가 SRAM 4 KiB
                let bank = u32::from(self.bank[0] & 3);
                if bank == 0 {
                    for h in 0..2u16 {
                        let mix = self.mix_first + h;
                        mem.copy_bytes(self.block(u32::from(h) * 2 + 1), 0, mix, 0, 4096);
                        mem.copy_bytes(self.sram_first, 0, mix, 4096, 4096);
                    }
                }
                for b in 0..8usize {
                    let k = (b & 3) as u32;
                    let blk = if bank == 0 && k & 1 != 0 { self.mix_first + (k >> 1) as u16 } else { self.block(bank * 4 + k) };
                    rd(mem, b, blk);
                }
            }
            GameMaster2 => {
                rd(mem, 2, self.block(0));
                for i in 1..4 {
                    let r = self.bank[i];
                    if r & 0x10 != 0 {
                        // SRAM 4 KiB 칸을 8 KiB 창에 두 번
                        let seg = usize::from((r >> 5) & 1) * 4096;
                        let mix = self.mix_first + (i - 1) as u16;
                        mem.copy_bytes(self.sram_first, seg, mix, 0, 4096);
                        mem.copy_bytes(self.sram_first, seg, mix, 4096, 4096);
                        rd(mem, 2 + i, mix);
                    } else {
                        rd(mem, 2 + i, self.block(u32::from(r & 0x0F)));
                    }
                }
            }
            LodeRunner => {
                // 8000~BFFF 만 (실물·openMSX). 9.0.23 처럼 4000h 에도 보이면 원본 롬(INIT 없이 BASIC 글로 시작)이 부팅에서 멈춘다
                rd(mem, 4, self.block(u32::from(self.bank[2])));
                rd(mem, 5, self.block(u32::from(self.bank[3])));
            }
            _ => {
                // 9.0.23 cm_default: 4000~BFFF = 뱅크 4개 (Nettou: 비트 7 = 음성 칩 창 → FFh)
                for i in 0..4 {
                    let blk = if self.mapper == Nettou && self.bank[i] & 0x80 != 0 {
                        FF_BLOCK
                    } else {
                        self.block(u32::from(self.bank[i] & if self.mapper == Nettou { 0x7F } else { 0xFF }))
                    };
                    rd(mem, 2 + i, blk);
                }
            }
        }
    }

    fn mfrp_sub(&self, a: u16) -> usize {
        if self.mp_cfg & 0x10 != 0 { usize::from((self.mp_sub >> (2 * (a >> 14))) & 3) } else { 0 }
    }
    /// MFR SCC+ 플래시 주소 (9.0.23 `mfrp_flash_addr`, 없으면 u32::MAX)
    fn mfrp_flash_addr(&self, a: u16) -> u32 {
        let sub = self.mfrp_sub(a);
        let t = if self.mp_cfg & 0xC0 == 0x40 {
            (u32::from(self.mp_bank[sub][usize::from(a >> 14)]) + u32::from(self.mp_off)) * 0x4000 + u32::from(a & 0x3FFF)
        } else {
            let pg = u32::from(a >> 13).wrapping_sub(2);
            if pg >= 4 {
                return u32::MAX;
            }
            (u32::from(self.mp_bank[sub][pg as usize]) + u32::from(self.mp_off)) * 0x2000 + u32::from(a & 0x1FFF)
        };
        (0x40000 * sub as u32 + t) & 0xFFFFF
    }
    fn mfrp_scc_on(&self) -> bool {
        matches!(self.mp_cfg & 0xE0, 0x00 | 0x20)
    }

    // ------------------------------------------------------------ Sony HBI-55 (9.0.23 5.2.45)
    // 2 KiB SRAM 두 개(4 KiB) + 자기 i8255 (포트 B0h~B3h). A = 주소 0~7, B = 비트 0~3 주소 8~11 · 비트 6 CE · 비트 7 1 = 읽기(OE) 0 = 쓰기(WE),
    // C = 자료 (제어 89h 입력 / 80h 출력). 리셋은 ppi·SRAM 을 건드리지 않음 (cr_default 만 — 꽂을 때만 0).
    /// 포트 B0h~B3h 읽기 (9.0.23 `hbi55_read`)
    pub fn hbi55_read(&self, p: u8) -> u8 {
        let b = self.ppi[1];
        match p & 3 {
            0 => self.ppi[0],
            1 => b,
            2 => {
                if self.ppi[3] & 0x09 == 0 {
                    return self.ppi[2]; // C 출력 모드: 래치 그대로
                }
                if b & 0xC0 == 0xC0 { self.hbi_sram[usize::from(b & 0x0F) << 8 | usize::from(self.ppi[0])] } else { 0xFF } // CE + OE
            }
            _ => self.ppi[3],
        }
    }
    /// CE + WE + C 출력 → 쓰기 (9.0.23 `hbi55_strobe`)
    fn hbi55_strobe(&mut self) {
        let b = self.ppi[1];
        if b & 0xC0 != 0x40 || self.ppi[3] & 0x09 != 0 {
            return;
        }
        let a = usize::from(b & 0x0F) << 8 | usize::from(self.ppi[0]);
        if self.hbi_sram[a] != self.ppi[2] {
            self.hbi_sram[a] = self.ppi[2];
            self.hbi_dirty = true;
        }
    }
    /// 포트 B0h~B3h 쓰기 (9.0.23 `hbi55_write`)
    pub fn hbi55_write(&mut self, p: u8, v: u8) {
        match p & 3 {
            0..=2 => {
                self.ppi[usize::from(p & 3)] = v;
                self.hbi55_strobe();
            }
            _ => {
                if v & 0x80 != 0 {
                    self.ppi[3] = v;
                    self.ppi[2] = 0; // 모드 설정: 8255 는 출력 래치를 지움
                } else {
                    let k = 1u8 << ((v >> 1) & 7);
                    self.ppi[2] = if v & 1 != 0 { self.ppi[2] | k } else { self.ppi[2] & !k };
                    self.hbi55_strobe();
                }
            }
        }
    }

    // ------------------------------------------------------------ 쓰기
    /// 매퍼 쓰기 (9.0.23 `cart_wr_fn` — `cw_*`). SCC 레지스터·DAC 는 결과로 돌려줌.
    pub fn write(&mut self, mem: &mut MemoryMap<'_>, a: u16, v: u8) -> WriteOut {
        use Mapper::*;
        let mut o = WriteOut::default();
        let win = (0x4000..0xC000).contains(&a);
        let w = usize::from(a >> 13).wrapping_sub(2); // 4000~BFFF 의 창 0~3
        match self.mapper {
            Plain | Mirrored | Multi30 | Hbi55 | Rs232 | Mmedia => {}
            Y8960 => o.remap = self.y8_write(mem, a, v),
            MsxWrite => {
                if (0x6000..0x8000).contains(&a) {
                    let i = usize::from((a >> 12) & 1) * 2;
                    self.bank[i] = v.wrapping_mul(2);
                    self.bank[i + 1] = v.wrapping_mul(2).wrapping_add(1);
                    o.remap = true;
                }
            }
            Multi25 => {
                if a == 0 {
                    self.bank[0] = v & 0x3F;
                    o.remap = true;
                }
            }
            Net => {
                // 9.0.23 cw_net: 7F00h~7FFFh 만 RAM (읽기 표가 RAM 사본을 가리킴)
                if (0x7F00..0x8000).contains(&a) && self.banks8 >= 2 {
                    self.sram_poke(mem, usize::from(a - 0x6000), v);
                }
            }
            Generic8 => {
                if win {
                    self.bank[w] = v;
                    o.remap = true;
                }
            }
            Generic16 => {
                if win {
                    let p = w & 2;
                    self.bank[p] = v.wrapping_mul(2);
                    self.bank[p + 1] = v.wrapping_mul(2).wrapping_add(1);
                    o.remap = true;
                }
            }
            Konami => {
                if (0x6000..0xC000).contains(&a) {
                    self.bank[w] = v;
                    o.remap = true;
                }
            }
            KonamiScc => {
                if (0x9800..0xA000).contains(&a) && self.bank[2] & 0x3F == 0x3F {
                    o.scc = Some(SccWrite::Normal(a as u8, v));
                } else if a & 0x1800 == 0x1000 && win {
                    self.bank[w] = v;
                    o.remap = true;
                }
            }
            SccPlus => {
                if a == 0xBFFE || a == 0xBFFF {
                    self.scc_mode = v;
                    o.remap = true;
                    return o;
                }
                let plus = self.scc_mode & 0x20 != 0;
                if plus && self.bank[3] & 0x80 != 0 && (0xB800..0xBFFE).contains(&a) {
                    o.scc = Some(SccWrite::Plus(a as u8, v));
                } else if !plus && self.bank[2] & 0x3F == 0x3F && (0x9800..0xA000).contains(&a) {
                    o.scc = Some(SccWrite::Normal(a as u8, v));
                } else if win {
                    if self.scc_mode & 0x10 != 0 || (w < 3 && self.scc_mode & (1 << w) != 0) {
                        self.poke(mem, u32::from(self.bank[w]), a, v); // RAM 쓰기 허용
                    } else if a & 0x1800 == 0x1000 {
                        self.bank[w] = v;
                        o.remap = true;
                    }
                }
            }
            Ascii8 | Nettou => {
                if (0x6000..0x8000).contains(&a) {
                    self.bank[usize::from((a >> 11) & 3)] = v;
                    o.remap = true;
                }
            }
            Ascii16 => {
                if (0x6000..0x8000).contains(&a) && a & 0x0800 == 0 {
                    let i = usize::from((a >> 12) & 1) * 2;
                    self.bank[i] = v.wrapping_mul(2);
                    self.bank[i + 1] = v.wrapping_mul(2).wrapping_add(1);
                    self.xbank[i / 2] = u16::from(v);
                    o.remap = true;
                }
            }
            Ascii8Sram => {
                if (0x6000..0x8000).contains(&a) {
                    self.bank[usize::from((a >> 11) & 3)] = v;
                    o.remap = true;
                } else if (0x8000..0xC000).contains(&a) && u32::from(self.bank[w]) & self.sram_bit() != 0 {
                    if self.sram_kb == 2 {
                        for k in 0..4 {
                            self.sram_poke(mem, usize::from(a & 0x7FF) + k * 0x800, v); // 2 KiB 는 8 KiB 안에 네 번 거울
                        }
                    } else {
                        let off = self.sram_off8(u32::from(self.bank[w])) as usize + usize::from(a & 0x1FFF);
                        self.sram_poke(mem, off, v);
                    }
                }
            }
            Ascii16Sram => {
                if (0x6000..0x8000).contains(&a) && a & 0x0800 == 0 {
                    let i = usize::from((a >> 12) & 1) * 2;
                    self.bank[i] = v.wrapping_mul(2);
                    self.bank[i + 1] = v.wrapping_mul(2).wrapping_add(1);
                    o.remap = true;
                } else if (0x8000..0xC000).contains(&a) && self.ascii16_sram_sel(u32::from(self.bank[2] >> 1)) {
                    for k in 0..4 {
                        self.sram_poke(mem, usize::from(a & 0x7FF) + k * 0x800, v);
                    }
                }
            }
            FmPac => {
                if a == 0x5FFE || a == 0x5FFF {
                    self.sram_key[usize::from(a & 1)] = v;
                    self.sram_on = self.sram_key == [0x4D, 0x69];
                    o.remap = true; // 켤 때도 다시 맞춰야 SRAM 이 바로 보임 (openMSX MSXFmPac)
                } else if (0x4000..0x5FFE).contains(&a) && self.sram_on {
                    self.sram_poke(mem, usize::from(a & 0x1FFF), v);
                } else if a == 0x7FF7 {
                    self.bank[0] = (v & 3) * 2;
                    self.bank[1] = (v & 3) * 2 + 1;
                    o.remap = true;
                }
                // 7FF4h·7FF5h = OPLL (소리칩은 단계 3)
            }
            Pac => {
                if a == 0x5FFE || a == 0x5FFF {
                    self.sram_key[usize::from(a & 1)] = v;
                    self.sram_on = self.sram_key == [0x4D, 0x69];
                    o.remap = true;
                } else if (0x4000..0x5FFE).contains(&a) && self.sram_on {
                    self.sram_poke(mem, usize::from(a & 0x1FFF), v);
                }
            }
            Sunrise => {
                // 제어(비트 0 IDE 켜기, 비트 7~3 = 뱅크 번호를 뒤집은 것). IDE 레지스터 쪽은 기계가 맡는다.
                if a & 0xBF04 == 0x0104 && (0x4000..0x8000).contains(&a) {
                    let r = (v & 0xF8).reverse_bits();
                    let nb = (self.size / 16384).max(1);
                    self.ide_ctl = v;
                    let bank = (u32::from(r) % nb) * 2;
                    self.bank[0] = bank as u8;
                    self.bank[1] = (bank + 1) as u8;
                    o.remap = true;
                }
            }
            Vhd => {
                // 9.0.23 cw_vhd (3.7.1): Nextor CHGBNK = LD (6000h),A — 16 KiB 뱅크
                if a & 0xF800 == 0x6000 {
                    let nb = (self.size / 16384).max(1);
                    let bank = (u32::from(v) % nb) * 2;
                    self.bank[0] = bank as u8;
                    self.bank[1] = (bank + 1) as u8;
                    o.remap = true;
                }
            }
            Dos2 => {
                if a & 0xF800 == 0x6000 || a == 0x7FFE {
                    self.bank[0] = (v & 3) * 2;
                    self.bank[1] = (v & 3) * 2 + 1;
                    o.remap = true;
                }
            }
            MegaRam => {
                if win {
                    if self.mram_we {
                        self.poke(mem, u32::from(self.bank[w]), a, v);
                    } else {
                        self.bank[w] = (u32::from(v) % u32::from(self.banks8.max(1))) as u8;
                        o.remap = true;
                    }
                }
            }
            Ram => {
                let blk = mem.slot_wr[self.slot][self.sub][usize::from(a >> 13)];
                mem.block_mut(blk)[usize::from(a & 0x1FFF)] = v;
            }
            RType => {
                if (0x4000..0x8000).contains(&a) {
                    let v = v & if v & 0x10 != 0 { 0x17 } else { 0x1F };
                    self.bank[2] = v * 2;
                    self.bank[3] = v * 2 + 1;
                    o.remap = true;
                }
            }
            Zemina80 => {
                if (0x4000..=0x4003).contains(&a) {
                    self.bank[usize::from(a & 3)] = v;
                    o.remap = true;
                }
            }
            Zemina126 => {
                if a == 0x4000 || a == 0x4001 {
                    let i = usize::from(a & 1) * 2;
                    self.bank[i] = v.wrapping_mul(2);
                    self.bank[i + 1] = v.wrapping_mul(2).wrapping_add(1);
                    o.remap = true;
                }
            }
            HarryFox => {
                if (0x6000..0x8000).contains(&a) {
                    let i = if a >= 0x7000 { 2 } else { 0 };
                    self.bank[i] = (v & 1) * 4 + i as u8;
                    self.bank[i + 1] = (v & 1) * 4 + i as u8 + 1;
                    o.remap = true;
                }
            }
            CrossBlaim => {
                if a == 0x4045 {
                    self.bank[2] = (v & 3) * 2;
                    self.bank[3] = (v & 3) * 2 + 1;
                    o.remap = true;
                }
            }
            LodeRunner => {
                if a < 0x4000 {
                    self.bank[2] = v.wrapping_mul(2);
                    self.bank[3] = v.wrapping_mul(2).wrapping_add(1);
                    o.remap = true;
                }
            }
            Quran => {
                if (0x5000..0x6000).contains(&a) {
                    self.bank[usize::from((a >> 10) & 3)] = v;
                    o.remap = true;
                }
            }
            EseScc => {
                if win {
                    if self.bank[2] == 0x3F && (0x9800..0xA000).contains(&a) {
                        o.scc = Some(SccWrite::Normal(a as u8, v));
                    } else if a | 1 == 0x7FFF {
                        self.ese_we = v & 0x10 != 0;
                    } else if self.ese_we && w < 2 {
                        self.poke(mem, u32::from(self.bank[w]), a, v);
                        self.sram_dirty = true;
                    } else if a & 0x1800 == 0x1000 && (w >= 2 || !self.ese_we) {
                        self.bank[w] = v & 0x3F;
                        o.remap = true;
                    }
                }
            }
            EseRam => {
                if (0x6000..0x8000).contains(&a) {
                    self.bank[usize::from((a >> 11) & 3)] = v;
                    o.remap = true;
                } else if win && self.bank[w] & 0x80 != 0 {
                    self.poke(mem, u32::from(self.bank[w] & 0x7F), a, v);
                    self.sram_dirty = true;
                }
            }
            MegaScsi => {
                // 9.0.23 cw_megascsi: 0x6000/6800/7000/7800 = 뱅크 (비트 7 = 쓰기, 0x40~0x7F = SPC)
                if win {
                    if (0x6000..0x8000).contains(&a) {
                        self.bank[usize::from((a >> 11) & 3)] = v;
                        o.remap = true;
                    } else {
                        let bv = self.bank[w];
                        if bv & 0xC0 == 0x40 {
                            o.spc = Some((a, v));
                        } else if bv & 0x80 != 0 {
                            self.poke(mem, u32::from(bv), a, v);
                            self.sram_dirty = true;
                        }
                    }
                }
            }
            WaveScsi => {
                // 9.0.23 cw_wavescsi (= Ese-SCC + SPC): 0x4000 창 = SPC(7FFEh/F 비트 6 켜고 쓰기 허용 끔), 7FFEh/F 비트 4 = 쓰기 허용
                if win {
                    if w == 0 && self.scc_mode & 0x40 != 0 && !self.ese_we {
                        o.spc = Some((a, v));
                    } else if self.bank[2] == 0x3F && (0x9800..0xA000).contains(&a) {
                        o.scc = Some(SccWrite::Normal(a as u8, v));
                    } else if a | 1 == 0x7FFF {
                        self.ese_we = v & 0x10 != 0;
                        self.scc_mode = v & 0x40;
                        self.bank[0] = (self.bank[0] & 0x3F) | (v & 0x40);
                        o.remap = true;
                    } else if self.ese_we && w < 2 {
                        self.poke(mem, u32::from(self.bank[w]), a, v);
                        self.sram_dirty = true;
                    } else if a & 0x1800 == 0x1000 {
                        self.bank[w] = (v & 0x3F) | if w == 0 { self.scc_mode & 0x40 } else { 0 };
                        o.remap = true;
                    }
                }
            }
            FsCa1 => {
                // 9.0.23 cw_fsca1
                let o15 = a & 0x7FFF;
                if o15 == 0x7FFE {
                    self.bank[0] = v & 3;
                    o.remap = true;
                } else if o15 == 0x7FFF {
                    self.scc_mode = v; // 비트 0: 포트 C0h·C1h
                } else if self.bank[0] & 3 == 0 && (o15 & 0x3FFF) >= 0x3000 {
                    let r = usize::from((o15 & 0x3FFF) - 0x3000);
                    self.sram_poke(mem, r, v);
                    mem.block_mut(self.mix_first)[4096 + r] = v;
                    mem.block_mut(self.mix_first + 1)[4096 + r] = v;
                }
            }
            GameMaster2 => {
                let pg = match a & 0xF000 {
                    0x6000 => 1,
                    0x8000 => 2,
                    0xA000 => 3,
                    _ => 0,
                };
                if pg != 0 {
                    self.bank[pg] = v & 0x3F;
                    o.remap = true;
                } else if (0xB000..0xC000).contains(&a) && self.bank[3] & 0x10 != 0 {
                    // SRAM 쓰기는 B000~BFFF 만
                    let sg = (self.bank[3] >> 5) & 1;
                    let off = usize::from(a & 0xFFF);
                    self.sram_poke(mem, usize::from(sg) * 4096 + off, v);
                    for i in 1..4 {
                        if self.bank[i] & 0x10 != 0 && (self.bank[i] >> 5) & 1 == sg {
                            let mix = mem.block_mut(self.mix_first + (i - 1) as u16);
                            mix[off] = v;
                            mix[4096 + off] = v;
                        }
                    }
                }
            }
            MfrScc => {
                if win {
                    let fa = (u32::from(self.bank[w] & 0x3F) * 0x2000 + u32::from(a & 0x1FFF)) % self.size;
                    if (0x9800..0xA000).contains(&a) && self.bank[2] & 0x3F == 0x3F {
                        o.scc = Some(SccWrite::Normal(a as u8, v));
                    }
                    if a & 0x1800 == 0x1000 {
                        self.bank[w] = v;
                        o.remap = true;
                    }
                    if self.flash_write(mem, fa, v) {
                        o.remap = true;
                    }
                }
            }
            MfrSccP => self.cw_mfrscp(mem, a, v, &mut o),
            FrScc => self.cw_frscc(mem, a, v, &mut o),
            Ascii16X => {
                let pg = usize::from((a >> 14) & 1);
                let fa = (u32::from(self.xbank[pg ^ 1]) << 14) | u32::from(a & 0x3FFF);
                let chg = self.flash_write(mem, fa, v);
                if a & 0x3FFF >= 0x2000 {
                    self.xbank[usize::from((a >> 12) & 1)] = (a & 0x0F00) | u16::from(v);
                    o.remap = true;
                } else {
                    o.remap = chg;
                }
            }
            Yamanooto => self.cw_yamanooto(mem, a, v, &mut o),
            MatraInk => {
                let fa = (u32::from(a) + 0x10000) % self.size;
                o.remap = self.flash_write(mem, fa, v);
            }
            Neo8 | Neo16 => {
                let bb = usize::from((a >> 11) & 7);
                let w = if self.mapper == Neo8 {
                    if bb < 2 {
                        return o;
                    }
                    bb - 2
                } else {
                    if bb < 2 || bb & 1 != 0 {
                        return o;
                    }
                    (bb >> 1) - 1
                };
                let x = self.xbank[w];
                self.xbank[w] = if a & 1 != 0 { (x & 0x00FF) | (u16::from(v & 0x3F) << 8) } else { (x & 0x3F00) | u16::from(v) };
                o.remap = true;
            }
            _ => {} // 장치가 필요한 매퍼 (뒤 단계)
        }
        o
    }

    /// 9.0.23 `cw_mfrscp` (Mega Flash ROM SCC+)
    fn cw_mfrscp(&mut self, mem: &mut MemoryMap<'_>, a: u16, v: u8, o: &mut WriteOut) {
        let fa = self.mfrp_flash_addr(a); // 다른 레지스터가 바뀌기 전 주소
        if self.mp_cfg & 0x10 != 0 && a == 0xFFFF {
            self.mp_sub = v;
            o.remap = true;
        }
        if self.mp_cfg & 0x04 == 0 && a & 0xFFFE == 0x7FFE {
            self.mp_cfg = v;
            o.remap = true;
        }
        if self.mfrp_scc_on() {
            if a & 0xFFFE == 0xBFFE {
                self.scc_mode = v;
                o.remap = true;
            }
            let plus = self.scc_mode & 0x20 != 0;
            let scc = !plus && self.mp_sccb[2] & 0x3F == 0x3F;
            let sccp = plus && self.mp_sccb[3] & 0x80 != 0;
            let ram2 = self.scc_mode & 0x24 == 0x24 || self.scc_mode & 0x10 != 0;
            let ram3 = self.scc_mode & 0x10 != 0;
            if (scc && !ram2 && (0x9800..0xA000).contains(&a)) || (sccp && !ram3 && (0xB800..0xC000).contains(&a)) {
                o.scc = Some(if plus { SccWrite::Plus(a as u8, v) } else { SccWrite::Normal(a as u8, v) });
                return; // SCC 레지스터가 보이면 플래시는 명령을 안 받음
            }
        }
        let sub = self.mfrp_sub(a);
        let pg = usize::from(a >> 13).wrapping_sub(2);
        if self.mp_cfg & 0x02 == 0 && pg < 4 {
            match self.mp_cfg & 0xE0 {
                0x00 => {
                    // Konami SCC: 5000/7000/9000/B000, 뱅크 0 에 비트 7 = 오프셋
                    if a & 0x1800 == 0x1000 {
                        self.mp_sccb[pg] = v;
                        if v & 0x80 != 0 && pg == 0 {
                            self.mp_off = v & 0x7F;
                        } else {
                            self.mp_bank[sub][pg] = v & if self.mp_cfg & 1 != 0 { 0x3F } else { 0x7F };
                        }
                        o.remap = true;
                    }
                }
                0x20 => {
                    // Konami: 6000/8000/A000 (+ 5000~57FF, 비트 3 이면 4000~5FFF 금지)
                    if !(self.mp_cfg & 0x08 != 0 && a < 0x6000) && !(a < 0x5000 || (0x5800..0x6000).contains(&a)) {
                        self.mp_bank[sub][pg] = v & if self.mp_cfg & 1 != 0 { 0x1F } else { 0x7F };
                        self.mp_sccb[pg] = v;
                        o.remap = true;
                    }
                }
                0x40 | 0x60 => {
                    self.mp_bank[sub][pg] = v;
                    o.remap = true;
                }
                0x80 | 0xA0 => {
                    if (0x6000..0x8000).contains(&a) {
                        self.mp_bank[sub][usize::from((a >> 11) & 3)] = v;
                        o.remap = true;
                    }
                }
                _ => {
                    if (0x6000..0x6800).contains(&a) {
                        self.mp_bank[sub][0] = v.wrapping_mul(2);
                        self.mp_bank[sub][1] = v.wrapping_mul(2).wrapping_add(1);
                        o.remap = true;
                    }
                    if (0x7000..0x7800).contains(&a) {
                        self.mp_bank[sub][2] = v.wrapping_mul(2);
                        self.mp_bank[sub][3] = v.wrapping_mul(2).wrapping_add(1);
                        o.remap = true;
                    }
                }
            }
        }
        if fa != u32::MAX && self.flash_write(mem, fa, v) {
            o.remap = true;
        }
    }

    /// 9.0.23 `cw_frscc` (popolon Flash-ROM SCC)
    fn cw_frscc(&mut self, mem: &mut MemoryMap<'_>, a: u16, v: u8, o: &mut WriteOut) {
        if a < 0x4000 {
            if a < 0x3800 {
                return;
            }
            if a & 4 != 0 {
                self.y_en = v & 3;
                return;
            }
            let x = self.xbank[4];
            let nv = if a & 1 != 0 { (x & 0x00FF) | (u16::from(v & 0x3F) << 8) } else { (x & 0x3F00) | u16::from(v) };
            if nv != x {
                self.xbank[4] = nv;
                o.remap = true;
            }
            return;
        }
        if a >= 0xC000 {
            return;
        }
        let pg = usize::from(a >> 13) - 2;
        let fa = ((u32::from(self.xbank[pg]) + u32::from(self.xbank[4])) & 0x7FF) * 0x2000 + u32::from(a & 0x1FFF);
        if self.xbank[2] & 0x3F == 0x3F && (0x9800..0xA000).contains(&a) {
            // SCC + DAC 레지스터
            match a as u8 {
                0xFB => self.y_cfg = v,
                0xFC => o.dac = Some(v),
                r => o.scc = Some(SccWrite::Normal(r, v)),
            }
        }
        if self.y_cfg & 0x10 != 0 && a < 0x5000 {
            o.dac = Some(v); // 코나미 DAC 창 (그동안 플래시 명령 못 받음)
        } else if self.flash_write(mem, fa, v) {
            o.remap = true;
        }
        if a & 0x1800 == 0x1000 {
            let x = self.xbank[pg];
            let nb = if self.y_en & 2 != 0 {
                if a & 1 != 0 { (x & 0x00FF) | (u16::from(v & 0x3F) << 8) } else { (x & 0x3F00) | u16::from(v) }
            } else {
                u16::from(v)
            };
            if nb != x {
                self.xbank[pg] = nb;
                o.remap = true;
            }
        }
    }

    /// 9.0.23 `cw_yamanooto` (openMSX Yamanooto.cc 와 같게 — 늘 창 다시)
    fn cw_yamanooto(&mut self, mem: &mut MemoryMap<'_>, a: u16, v: u8, o: &mut WriteOut) {
        o.remap = true;
        if (0x7FFC..=0x7FFF).contains(&a) {
            if a == 0x7FFF {
                self.y_en = v;
            } else if self.y_en & 1 != 0 {
                if a == 0x7FFD {
                    self.y_cfg = v;
                } else if a == 0x7FFE {
                    self.y_off = v;
                } else if self.y_cfg & 0x40 != 0 {
                    if self.y_fsm == 0 {
                        if v == 0x9F {
                            self.y_fsm = 1;
                        }
                    } else {
                        self.y_fsm = if self.y_fsm == 4 { 0 } else { self.y_fsm + 1 };
                    }
                }
            }
        }
        let a = if !(0x4000..0xC000).contains(&a) { a ^ 0x8000 } else { a };
        let pg = usize::from(a >> 13) - 2;
        if self.y_en & 0x10 != 0 {
            // 플래시 쓰기
            if self.y_cfg & 4 == 0 {
                let fa = (u32::from(self.xbank[pg] & 0x3FF) << 13) | u32::from(a & 0x1FFF);
                self.flash_write(mem, fa, v);
            }
        } else {
            let off = (u32::from(self.y_off) << 2) | u32::from((self.y_cfg & 0x30) >> 4);
            if self.y_cfg & 8 != 0 {
                // Konami4: 뱅크 0 은 고정
                if self.y_cfg & 1 == 0 && a >= 0x6000 {
                    self.xbank[pg] = ((u32::from(v) + off) & 0x3FF) as u16;
                    self.y_raw[pg] = v;
                }
            } else {
                let plus = self.scc_mode & 0x20 != 0;
                if (plus && self.y_raw[3] & 0x80 != 0 && (0xB800..0xBFFE).contains(&a)) || (!plus && self.y_raw[2] & 0x3F == 0x3F && (0x9800..0xA000).contains(&a)) {
                    o.scc = Some(if plus { SccWrite::Plus(a as u8, v) } else { SccWrite::Normal(a as u8, v) });
                }
                if a & 0x1800 == 0x1000 && self.y_cfg & 1 == 0 {
                    self.xbank[pg] = ((u32::from(v) + off) & 0x3FF) as u16;
                    self.y_raw[pg] = v;
                }
                if a & 0xFFFE == 0xBFFE {
                    self.scc_mode = v;
                }
            }
        }
    }

    // ------------------------------------------------------------ 읽기·자리
    /// SCC 창이 보이는 칸 (9.0.23 `mc_scc`)
    fn scc_block(&self, b: usize) -> bool {
        use Mapper::*;
        let plus = self.scc_mode & 0x20 != 0;
        match self.mapper {
            KonamiScc | MfrScc | EseScc | WaveScsi => b == 4 && self.bank[2] & 0x3F == 0x3F,
            SccPlus if !plus => b == 4 && self.bank[2] & 0x3F == 0x3F,
            SccPlus => b == 5 && self.bank[3] & 0x80 != 0,
            FrScc => b == 4 && self.xbank[2] & 0x3F == 0x3F,
            MfrSccP if self.mp_cfg & 0xE0 <= 0x20 => {
                if !plus {
                    b == 4 && self.mp_sccb[2] & 0x3F == 0x3F
                } else {
                    b == 5 && self.mp_sccb[3] & 0x80 != 0
                }
            }
            Yamanooto if self.y_cfg & 8 == 0 => {
                if !plus {
                    b == 4 && self.y_raw[2] & 0x3F == 0x3F
                } else {
                    b == 5 && self.y_raw[3] & 0x80 != 0
                }
            }
            _ => false,
        }
    }

    /// MB89352 창이 보이는 칸인가 (9.0.23 `mc_spc`): MEGA-SCSI = 뱅크 0x40~0x7F 인 4000~BFFF 칸, WAVE-SCSI = 4000~5FFF 만
    pub fn spc_window(&self, b: usize) -> bool {
        match self.mapper {
            Mapper::MegaScsi => (2..=5).contains(&b) && self.bank[b - 2] & 0xC0 == 0x40,
            Mapper::WaveScsi => b == 2 && self.scc_mode & 0x40 != 0 && !self.ese_we,
            _ => false,
        }
    }

    /// MEGA-SCSI·WAVE-SCSI 의 SRAM 전체 (카트리지 메모리 = 롬 버퍼)
    pub fn sram<'m>(&self, mem: &'m MemoryMap<'_>) -> &'m [u8] {
        if matches!(self.mapper, Mapper::MegaScsi | Mapper::WaveScsi) {
            &mem.region(self.first, usize::from(self.banks8))[..self.size as usize]
        } else {
            &[]
        }
    }
    /// SRAM 내용을 불러온다 (저장 파일에서 — `sram_dirty` 는 안 올림). 앞에서부터 `data.len()` 바이트(크기까지).
    pub fn sram_load(&mut self, mem: &mut MemoryMap<'_>, data: &[u8]) {
        if matches!(self.mapper, Mapper::MegaScsi | Mapper::WaveScsi) {
            let d = self.data(mem);
            let n = d.len().min(data.len());
            d[..n].copy_from_slice(&data[..n]);
        }
    }

    /// Sunrise IDE 레지스터 창(블록 3 의 7C00h~7EFFh)이 켜져 있는 칸인가 (9.0.23 `mc_ide`)
    pub fn sunrise_ide(&self, b: usize) -> bool {
        self.mapper == Mapper::Sunrise && b == 3 && self.ide_ctl & 1 != 0
    }

    /// 칸 장치 자리 (9.0.23 `memdev.inc`): (읽기 사슬 = Yamanooto 레지스터·SCC 창·MFR SCC+ FFFFh, 쓰기 사슬 = 매퍼 레지스터 `mc_hook`).
    /// Lode Runner 의 0000~3FFF 받기(슬롯 상관없음)는 기계가 따로.
    pub fn claims(&self, b: usize) -> (bool, bool) {
        use Mapper::*;
        if self.mapper == Y8960 {
            // 읽기: MMIO(7FE0h·7FE1h·7FFFh)가 있는 칸 3 과 SCC 창, 쓰기: 4000h~BFFFh
            let win = (2..=5).contains(&b);
            return (win && (b == 3 || self.bank[b - 2] == crate::y8960::SCC_BANK), win);
        }
        let yam = self.mapper == Yamanooto && b == 3 && self.y_en & 1 != 0;
        let mfrp = self.mapper == MfrSccP && b == 7 && self.mp_cfg & 0x10 != 0;
        let sfg_rd = self.mapper == Sfg && b == usize::from(self.plain_base) + 1; // 레지스터 3FF0h~3FF7h 가 든 칸
        let rd = yam || self.scc_block(b) || mfrp || self.sunrise_ide(b) || sfg_rd || self.spc_window(b);
        let wr = !matches!(self.mapper, Plain | Mirrored | Multi30 | Hbi55 | Rs232 | Mmedia)
            && if self.mapper == Multi25 {
                b == 0
            } else if self.mapper == Sfg {
                // SFG 는 자기 롬 칸만 (CX5M-2)
                b >= usize::from(self.plain_base) && b < usize::from(self.plain_base) + usize::from(self.banks8)
            } else {
                (2..=5).contains(&b) || matches!(self.mapper, FsCa1 | MatraInk | Ascii16X | Yamanooto | Neo8 | Neo16 | MfrSccP | FrScc)
            };
        (rd, wr)
    }

    /// Y8960 의 MMIO 창(7FE0h·7FE1h·7FF0h~7FFFh)이 열려 있는가: RAM 모드가 아니거나 BANK1 이 ROM 뱅크(0~15, 32~47)
    pub fn y8_mio_open(&self) -> bool {
        !self.y8_ram || self.bank[1] & 0x10 == 0
    }

    /// Y8960 의 SCC 레지스터 창 안이면 창 시작(9800h·7800h)부터의 자리
    pub fn y8_scc_off(&self, a: u16) -> Option<u16> {
        let w = usize::from(a >> 13).checked_sub(2).filter(|&w| w < 4)?;
        (self.bank[w] == crate::y8960::SCC_BANK && a & 0x1800 == 0x1800 && (w == 2 || (w == 1 && self.y8_ram))).then_some(a & 0x7FF)
    }

    /// Y8960 의 뱅크·모드 레지스터와 RAM 쓰기. 창을 다시 맞춰야 하면 `true`
    fn y8_write(&mut self, mem: &mut MemoryMap<'_>, a: u16, v: u8) -> bool {
        let Some(w) = usize::from(a >> 13).checked_sub(2).filter(|&w| w < 4) else { return false };
        if a & 0xF800 == 0x4800 {
            // 4XFBh = 모드, 4XFCh~4XFFh = 뱅크 (RAM 모드에서만)
            let lo = a & 0xFF;
            if lo == 0xFB {
                let changed = self.y8_ram != (v & 1 != 0);
                self.y8_ram = v & 1 != 0;
                return changed;
            }
            if lo >= 0xFC && self.y8_ram {
                self.bank[usize::from(lo & 3)] = v & 63;
                return true;
            }
        }
        if !self.y8_ram {
            if a & 0x1800 == 0x1000 {
                self.bank[w] = v & 63; // 5000h·7000h·9000h·B000h (SCC 방식)
                return true;
            }
            return false;
        }
        let b = self.bank[w];
        if w != 0 && b & 0x10 != 0 && b != crate::y8960::SCC_BANK {
            mem.block_mut(self.first + u16::from(b & 31))[usize::from(a & 0x1FFF)] = v;
        }
        false
    }

    /// 읽기 사슬 (9.0.23 `mr_yam` → `mr_scc` → `mr_mfrp`). 내 것이 아니면 `None`.
    pub fn read(&self, a: u16) -> Option<u8> {
        let b = usize::from(a >> 13);
        if self.mapper == Mapper::Yamanooto && b == 3 && self.y_en & 1 != 0 && a >= 0x7FFC {
            const FID: [u8; 5] = [0xFF, 0x1F, 0x23, 0x00, 0x00];
            return Some(match a {
                0x7FFF => self.y_en,
                0x7FFE => self.y_off,
                0x7FFD => self.y_cfg | 0x80,
                _ => {
                    if self.y_cfg & 0x40 != 0 {
                        FID[usize::from(if self.y_fsm < 5 { self.y_fsm } else { 0 })]
                    } else {
                        0xFF
                    }
                }
            });
        }
        if self.scc_block(b) && a & 0x1FFF >= 0x1800 {
            if a >= 0xBFFE {
                return Some(self.scc_mode);
            }
            let plus = matches!(self.mapper, Mapper::SccPlus | Mapper::Yamanooto | Mapper::MfrSccP) && self.scc_mode & 0x20 != 0;
            return Some(if plus { self.scc.read_plus(a as u8) } else { self.scc.read(a as u8) });
        }
        if self.mapper == Mapper::MfrSccP && b == 7 && self.mp_cfg & 0x10 != 0 && a == 0xFFFF {
            return Some(!self.mp_sub);
        }
        None
    }
}

impl crate::state::Field for Cart {
    fn st(&mut self, v: &mut dyn crate::state::Visit, name: &str) {
        v.enter(name);
        // 매퍼는 적기만 한다(껍데기가 같은 롬·매퍼로 다시 꽂은 뒤 불러옴 — 불러올 때 바꾸지 않음)
        crate::state::en(v, "mapper", &mut self.mapper, |m| m as u8, |_| None);
        crate::st_fields!(v, self; bank, banks8, first, plain_base, size, slot, sub, internal, scc, sram_first, id_first, mix_first, sram_kb, sram_key, sram_on, scc_mode, mram_we, ese_we, xbank, flash, y_en, y_cfg, y_off, y_raw, y_fsm, ide_ctl, ide_hi, mp_cfg, mp_off, mp_sub, mp_bank, mp_sccb);
        if self.mapper == Mapper::Hbi55 {
            crate::st_fields!(v, self; ppi, hbi_sram, hbi_dirty);
        }
        if self.mapper == Mapper::Y8960 {
            crate::st_fields!(v, self; y8_ram);
        }
        if self.mapper == Mapper::Rs232 {
            self.rs.st(v, "rs");
        }
        if self.mapper.has_psg() {
            // 카트리지 안 PSG (2026-11-28 부터 — 그 앞 상태 파일·9.0.23 은 PSG1 덩이의 `psg2` 하나에서 옴, [`crate::msx::Msx::st_chunks`])
            self.psg.st(v, "psg");
        }
        if self.mapper == Mapper::Sfg {
            // SFG 칩 (2026-11-28 부터 — 그 앞 상태 파일·9.0.23 은 OPM·MUAR 덩이의 본체 한 벌에서 옴, [`crate::msx::Msx::st_chunks`])
            self.sfg.st(v, "sfg");
        }
        v.leave();
    }
}


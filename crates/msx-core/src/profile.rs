// made in Kim.T.W. 수정일 : 2026-12-25
//! 기종 설정 (D2). 정답지: 9.0.23 `src/profile.c`(`profile_parse`·`profile_cart_buf`)·`profile.h`·`src/devcat.c`(장치 목록 표).
//!
//! blueMSX 형식 `config.ini` 를 읽어 [`Profile`] 로. 표준 라이브러리·할당 없음 — 글자열은 원문(`&'a str`)을 빌린다.
//! 9.0.23 과 같은 규칙: 줄 앞뒤 공백 제거, `;`·`#` 주석, `[절]`, `[Slots]` 줄 = `슬롯 서브 시작블록 블록수 형식 "파일" ""`,
//! 장치 목록(형식 번호 → 영역 종류·기능 깃발·내장 카트리지 매퍼)으로 해석, 겹치는 영역·범위 밖은 오류.
//! C 의 고정 길이 칸(이름 64·32 …, 파일 256)과 같게 자른다(바이트 기준 — 그 칸 크기 − 1).

/// 영역 수 상한 (9.0.23 `MAX_REGIONS`)
pub const MAX_REGIONS: usize = 16;
/// "지원 안 함" 목록 상한 (`MAX_UNSUPPORTED`)
pub const MAX_UNSUPPORTED: usize = 16;

/// 영역 종류 (9.0.23 `RegionType`, 번호 같음)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum RegionType {
    #[default]
    None = 0,
    Ram = 1,
    RomNormal,
    RomBasic,
    RamMapper,
    Kanji,
    DiskRom,
    RomDos2,
    Pac,
    Fw,
    Bunsetsu,
    Jisyo,
    Forte,
    Sunrise,
    Sfg,
    Cart,
    /// 9.0.23 에 없음(2026-12-25): 기종에 붙박인 HRA! Y8960 (형식 207 — 블루MSX Y8960 판의 ROM_Y8960). 파일 = 확장 BASIC 롬(없어도 됨)
    Y8960,
}

/// 9.0.23 `MapperType` 번호 중 장치 목록에 나오는 것 (`src/cart.h` 순서)
pub mod mt {
    pub const ASCII8: u8 = 3;
    pub const ASCII16: u8 = 4;
    pub const KONAMI: u8 = 1;
    pub const KONAMI_SCC: u8 = 2;
    pub const FMPAC: u8 = 5;
    pub const SCCPLUS: u8 = 7;
    pub const ASCII8_SRAM: u8 = 9;
    pub const ASCII16_SRAM: u8 = 10;
    pub const MEGARAM: u8 = 11;
    pub const RAM: u8 = 12;
    pub const RTYPE: u8 = 14;
    pub const HARRYFOX: u8 = 15;
    pub const NETTOU: u8 = 16;
    pub const ESERAM: u8 = 17;
    pub const MFRSCC: u8 = 18;
    pub const BEERIDE: u8 = 19;
    pub const GIDE: u8 = 20;
    pub const ESESCC: u8 = 21;
    pub const GOUDA: u8 = 22;
    pub const ZEMINA80: u8 = 25;
    pub const ZEMINA90: u8 = 26;
    pub const ZEMINA126: u8 = 27;
    pub const CROSSBLAIM: u8 = 28;
    pub const LODERUNNER: u8 = 29;
    pub const QURAN: u8 = 30;
    pub const MEGASCSI: u8 = 32;
    pub const WAVESCSI: u8 = 33;
    pub const MATRAINK: u8 = 34;
    pub const GAMEMASTER2: u8 = 37;
}

/// 기종 기능 깃발 (9.0.23 `DF_*`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Df {
    S1985,
    S1990,
    TrTimer,
    Pcm,
    TrPause,
    Midi,
    Matsu,
    MatsuTurbo,
    Y8950,
    Joyrex,
    Moon,
    F4N,
    F4I,
    Opll,
    /// AV 포트 F5h~F7h (종류 101 "Philips NMS-8280 Digitizer" — 9.0.23 은 아무 일 안 하는 줄, 2026-12-12)
    Av,
}

/// 블록 없는 줄의 뜻 (`DC_IO_*`)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Io {
    None,
    Feature(Df),
    Silent,
    Kanji,
    Jisyo,
}

/// 파일 없는 내장 카트리지 버퍼 규칙 (`DC_BUF_*`)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Buf {
    Fixed(u16, u8),
    ExtRam,
    MegaRam,
}

/// 블록 있는 줄의 뜻 (`DC_MEM_*`)
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mem {
    None,
    Region(RegionType, Option<Df>),
    MapRam,
    Audio,
    Cart(u8, Buf),
}

/// 장치 목록 한 줄 (9.0.23 `DevInfo` 에서 기종 읽기에 쓰는 칸만)
struct Dev {
    ty: i16,
    io: Io,
    mem: Mem,
    full: bool,
}

const fn d(ty: i16, io: Io, mem: Mem) -> Dev {
    Dev { ty, io, mem, full: false }
}
const fn full(ty: i16, mem: Mem) -> Dev {
    Dev { ty, io: Io::None, mem, full: true }
}
const fn r(t: RegionType) -> Mem {
    Mem::Region(t, None)
}
const fn c(m: u8) -> Mem {
    Mem::Cart(m, Buf::Fixed(0, 0xFF))
}
const fn cb(m: u8, kb: u16, fill: u8) -> Mem {
    Mem::Cart(m, Buf::Fixed(kb, fill))
}

use Io::{Feature as F, None as IN, Silent};
use Mem::None as MN;
use RegionType as R;

/// 9.0.23 `src/devcat.c` 의 표 (줄 순서 같음 — 같은 번호가 두 번 나오지 않으므로 찾기 결과도 같음)
static CAT: &[Dev] = &[
    d(23, IN, r(R::Ram)),
    d(93, IN, r(R::Ram)),
    d(111, IN, r(R::Ram)),
    full(22, Mem::MapRam),
    full(69, Mem::Cart(mt::RAM, Buf::ExtRam)),
    full(44, Mem::Cart(mt::MEGARAM, Buf::MegaRam)),
    d(20, IN, r(R::RomNormal)),
    d(66, IN, r(R::RomNormal)),
    d(21, IN, r(R::RomNormal)),
    d(57, IN, r(R::DiskRom)),
    d(143, IN, r(R::DiskRom)),
    d(63, IN, r(R::DiskRom)),
    d(64, IN, r(R::DiskRom)),
    d(65, IN, r(R::DiskRom)),
    d(67, IN, r(R::DiskRom)),
    d(2, IN, r(R::RomDos2)),
    d(98, IN, c(mt::BEERIDE)),
    d(97, IN, cb(mt::GIDE, 16, 0xFF)),
    d(96, IN, r(R::Sunrise)),
    d(135, IN, c(mt::GOUDA)),
    d(115, IN, cb(mt::MEGASCSI, 512, 0xFF)),
    d(129, IN, cb(mt::WAVESCSI, 512, 0xFF)),
    d(153, IN, MN),
    d(101, F(Df::Av), MN),
    d(32, F(Df::S1985), MN),
    d(58, F(Df::S1990), MN),
    d(33, F(Df::F4N), MN),
    d(34, F(Df::F4I), MN),
    d(59, F(Df::TrTimer), MN),
    d(90, F(Df::TrPause), MN),
    d(84, Silent, MN),
    d(43, IN, r(R::Pac)),
    d(16, IN, c(mt::FMPAC)),
    d(87, IN, c(mt::FMPAC)),
    d(88, F(Df::Midi), MN),
    d(78, IN, Mem::Region(R::RomNormal, Some(Df::Opll))),
    d(50, IN, Mem::Audio),
    d(80, F(Df::Y8950), MN),
    d(79, F(Df::Moon), MN),
    d(60, F(Df::Pcm), MN),
    d(106, IN, r(R::Sfg)),
    d(105, IN, r(R::Sfg)),
    d(147, F(Df::Joyrex), MN),
    d(148, IN, MN),
    d(92, IN, MN),
    d(134, IN, MN),
    d(110, IN, MN),
    d(146, IN, MN),
    d(26, F(Df::Matsu), MN),
    d(141, IN, r(R::RomNormal)),
    d(139, IN, r(R::Fw)),
    d(142, IN, r(R::Fw)),
    d(27, IN, r(R::Fw)),
    d(68, IN, r(R::Fw)),
    d(140, Silent, MN),
    d(28, IN, r(R::Bunsetsu)),
    d(29, Io::Jisyo, MN),
    d(24, Io::Kanji, MN),
    d(30, Io::Kanji, MN),
    d(31, IN, r(R::Fw)),
    d(77, IN, MN),
    d(102, IN, MN),
    d(103, IN, MN),
    d(100, IN, MN),
    d(104, IN, MN),
    d(138, IN, r(R::Forte)),
    d(19, IN, r(R::RomNormal)),
    d(42, IN, r(R::RomNormal)),
    d(39, IN, r(R::RomBasic)),
    d(86, IN, r(R::RomNormal)),
    d(5, IN, c(mt::ASCII8)),
    d(8, IN, c(mt::ASCII8_SRAM)),
    d(6, IN, c(mt::ASCII16)),
    d(9, IN, c(mt::ASCII16_SRAM)),
    d(38, IN, c(mt::ASCII8_SRAM)),
    d(7, IN, c(mt::GAMEMASTER2)),
    d(17, IN, c(mt::KONAMI)),
    d(91, IN, r(R::RomNormal)),
    d(62, IN, c(mt::KONAMI)),
    d(61, IN, r(R::RomNormal)),
    d(99, IN, MN),
    d(4, IN, c(mt::KONAMI)),
    d(3, IN, c(mt::KONAMI_SCC)),
    d(55, IN, cb(mt::KONAMI_SCC, 128, 0xFF)),
    d(54, IN, c(mt::KONAMI_SCC)),
    d(15, IN, cb(mt::SCCPLUS, 128, 0)),
    d(56, IN, cb(mt::SCCPLUS, 128, 0)),
    d(52, IN, cb(mt::SCCPLUS, 128, 0)),
    d(53, IN, cb(mt::SCCPLUS, 128, 0)),
    d(136, IN, cb(mt::MFRSCC, 512, 0xFF)),
    d(137, IN, cb(mt::MFRSCC, 512, 0xFF)),
    d(125, IN, cb(mt::ESESCC, 512, 0xFF)),
    d(120, IN, cb(mt::ESERAM, 512, 0xFF)),
    d(11, IN, c(mt::CROSSBLAIM)),
    d(40, IN, r(R::Fw)),
    d(12, IN, c(mt::HARRYFOX)),
    d(25, IN, c(mt::QURAN)),
    d(145, IN, c(mt::NETTOU)),
    d(41, IN, c(mt::LODERUNNER)),
    d(144, IN, cb(mt::MATRAINK, 512, 0xFF)),
    d(10, IN, c(mt::RTYPE)),
    d(109, IN, r(R::RomNormal)),
    d(18, IN, MN),
    d(13, IN, c(mt::ZEMINA80)),
    d(51, IN, c(mt::ZEMINA90)),
    d(14, IN, c(mt::ZEMINA126)),
    d(75, IN, MN),
    d(83, IN, MN),
    d(85, IN, MN),
    d(82, IN, MN),
    d(107, IN, MN),
    d(159, F(Df::MatsuTurbo), MN),
    // 9.0.23 에 없음: 기종 내장 Y8960
    d(207, IN, r(R::Y8960)),
];

fn find(ty: i32) -> Option<&'static Dev> {
    CAT.iter().find(|e| i32::from(e.ty) == ty)
}

/// 기종 영역 하나 (9.0.23 `ProfileRegion`)
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Region<'a> {
    pub slot: u8,
    pub sub: u8,
    /// 0..7
    pub start: u8,
    /// 1..8
    pub count: u8,
    pub kind: RegionType,
    /// config.ini 형식 번호
    pub blue: i32,
    /// config.ini 에 적힌 롬 경로 그대로 (RAM 이면 "")
    pub file: &'a str,
    /// 매퍼 RAM 크기 (8 KiB 단위)
    pub size_blocks: u16,
    /// [`RegionType::Cart`] 의 9.0.23 `MapperType` 번호
    pub cart_mapper: u8,
    /// 파일 없는 내장 카트리지 버퍼 채움 값
    pub cart_fill: u8,
    /// 파일 없는 내장 카트리지 버퍼 크기 (0 = 파일 크기)
    pub cart_size: u32,
}

/// 기종 설정 (9.0.23 `MachineProfile`)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile<'a> {
    pub id: &'a str,
    pub manufacturer: &'a str,
    pub model: &'a str,
    pub key_layout: &'a str,
    pub board: &'a str,
    pub z80_hz: u32,
    pub vdp: &'a str,
    pub vram_kib: i32,
    pub subslotted: [i32; 4],
    /// 외부 슬롯 A~E 가 연결된 기본 슬롯 (-1 = 없음)
    pub ext_slot: [i32; 5],
    /// 그 슬롯이 나뉘었을 때 서브슬롯
    pub ext_ss: [i32; 5],
    /// `[External Slots] X86MSXCartSlots=1`: 카트리지 1·2 = slot A·B 에 적힌 자리 그대로 (X86MSX 편집기에서 직접 고른 기종). 없으면 9.0.23 규칙
    pub cart_exact: bool,
    /// 실행 중·설정의 슬롯 확장(`msx::expand_prof`)이 기종 기본값과 달라 `cart_exact` 를 쉬는 중
    pub cart_expanded: bool,
    pub fdc_count: i32,
    pub regions: [Region<'a>; MAX_REGIONS],
    pub n_regions: usize,
    pub cmos: i32,
    pub cmos_battery: i32,
    pub opll: bool,
    pub y8950: bool,
    pub joyrex: bool,
    pub moonsound: bool,
    pub ms_rom: &'a str,
    pub s1985: bool,
    pub s1990: bool,
    pub trtimer: bool,
    pub pcm: bool,
    pub trpause: bool,
    /// 1 보통, 2 반전
    pub f4: u8,
    /// AV 포트 F5h~F7h 가 있는가 (종류 101)
    pub av: bool,
    pub midi: bool,
    pub midi_hw: bool,
    /// 1 = 교환 I/O, 2 = 터보 있음
    pub matsushita: u8,
    /// turbo R 내장 소프트웨어(종류 27·68 펌웨어 롬)를 붙이는가 (9.0.23 `msx_fw_turbor`, 기본 끔 — 끄면 그 영역은 빼고 켬). 셸이 [`Spec::new`](crate::msx::Spec::new) 전에 정함.
    pub fw_turbor: bool,
    /// 아직 지원하지 않는 장치 형식 번호
    pub unsupported: [i32; MAX_UNSUPPORTED],
    pub n_unsupported: usize,
    /// 아직 없는 장치가 차지한 [슬롯][서브슬롯]
    pub unknown_at: [[bool; 4]; 4],
}

impl Default for Profile<'_> {
    fn default() -> Self {
        Self {
            id: "",
            manufacturer: "",
            model: "",
            key_layout: "",
            board: "",
            z80_hz: 3_579_545,
            vdp: "",
            vram_kib: 16,
            subslotted: [0; 4],
            ext_slot: [1, 2, -1, -1, -1],
            ext_ss: [0; 5],
            cart_exact: false,
            cart_expanded: false,
            fdc_count: 0,
            regions: [Region::default(); MAX_REGIONS],
            n_regions: 0,
            cmos: 0,
            cmos_battery: 0,
            opll: false,
            y8950: false,
            joyrex: false,
            moonsound: false,
            ms_rom: "",
            s1985: false,
            s1990: false,
            trtimer: false,
            pcm: false,
            trpause: false,
            f4: 0,
            av: false,
            midi: false,
            midi_hw: false,
            matsushita: 0,
            fw_turbor: false,
            unsupported: [0; MAX_UNSUPPORTED],
            n_unsupported: 0,
            unknown_at: [[false; 4]; 4],
        }
    }
}

/// 해석 오류 (9.0.23 `err` 글자열과 같은 뜻)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError<'a> {
    /// "bad [Slots] line: …"
    BadSlotLine(&'a str),
    /// "slot/block out of range: …"
    OutOfRange(&'a str),
    /// "too many regions"
    TooManyRegions,
    /// "ROM region without file: …"
    RomWithoutFile(&'a str),
    /// "overlapping regions"
    Overlap,
    /// "no memory regions"
    NoRegions,
}

impl core::fmt::Display for ParseError<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Self::BadSlotLine(l) => write!(f, "bad [Slots] line: {l}"),
            Self::OutOfRange(l) => write!(f, "slot/block out of range: {l}"),
            Self::TooManyRegions => f.write_str("too many regions"),
            Self::RomWithoutFile(l) => write!(f, "ROM region without file: {l}"),
            Self::Overlap => f.write_str("overlapping regions"),
            Self::NoRegions => f.write_str("no memory regions"),
        }
    }
}

/// C 의 `char x[n]` 칸에 복사한 것과 같게: 앞 n−1 바이트 (글자 경계에서 자름)
fn cap(s: &str, n: usize) -> &str {
    if s.len() < n {
        return s;
    }
    let mut k = n - 1;
    while !s.is_char_boundary(k) {
        k -= 1;
    }
    &s[..k]
}

/// C `is_space`
fn is_space(c: u8) -> bool {
    matches!(c, b' ' | b'\t' | b'\r' | b'\n')
}

/// C `read_int`: 앞 공백(스페이스·탭) 무시, `-` 허용, 숫자 하나 이상. (값, 남은 글)
fn read_int(s: &str) -> Option<(i64, &str)> {
    let s = s.trim_start_matches([' ', '\t']);
    let (neg, s) = match s.strip_prefix('-') {
        Some(t) => (true, t),
        None => (false, s),
    };
    let n = s.bytes().take_while(u8::is_ascii_digit).count();
    if n == 0 {
        return None;
    }
    let mut x: i64 = 0;
    for b in s[..n].bytes() {
        x = x.wrapping_mul(10).wrapping_add(i64::from(b - b'0'));
    }
    Some((if neg { x.wrapping_neg() } else { x }, &s[n..]))
}

/// C `to_long` (실패 0)
fn to_long(s: &str) -> i64 {
    read_int(s).map_or(0, |v| v.0)
}

impl<'a> Profile<'a> {
    /// 영역 목록
    pub fn regions(&self) -> &[Region<'a>] {
        &self.regions[..self.n_regions]
    }

    /// 지원 안 함 목록
    pub fn unsupported(&self) -> &[i32] {
        &self.unsupported[..self.n_unsupported]
    }

    fn push_unsupported(&mut self, ty: i32) {
        if self.n_unsupported < MAX_UNSUPPORTED {
            self.unsupported[self.n_unsupported] = ty;
            self.n_unsupported += 1;
        }
    }

    /// C `set_feature`
    fn set_feature(&mut self, f: Df, file: &'a str) {
        match f {
            Df::S1985 => self.s1985 = true,
            Df::S1990 => self.s1990 = true,
            Df::TrTimer => self.trtimer = true,
            Df::Pcm => self.pcm = true,
            Df::TrPause => self.trpause = true,
            Df::Midi => {
                self.midi = true;
                self.midi_hw = true;
            }
            Df::Matsu => self.matsushita = 1,
            Df::MatsuTurbo => self.matsushita = 2,
            Df::Y8950 => self.y8950 = true,
            Df::Joyrex => self.joyrex = true,
            Df::Moon => {
                self.moonsound = true;
                self.ms_rom = cap(file, 128);
            }
            Df::F4N => self.f4 = 1,
            Df::F4I => self.f4 = 2,
            Df::Opll => self.opll = true,
            Df::Av => self.av = true,
        }
    }

    /// C `parse_slot_line`
    fn slot_line(&mut self, line: &'a str) -> Result<(), ParseError<'a>> {
        let mut v = [0i64; 5];
        let mut s = line;
        for x in &mut v {
            let (n, rest) = read_int(s).ok_or(ParseError::BadSlotLine(line))?;
            *x = n;
            s = rest;
        }
        let (slot, sub, start, count, ty) = (v[0] as i32, v[1] as i32, v[2] as i32, v[3] as i32, v[4] as i32);
        let mut file = "";
        if let Some(q) = s.find('"') {
            let t = &s[q + 1..];
            if let Some(e) = t.find('"')
                && e > 0
            {
                file = cap(&t[..e], 256);
            }
        }
        let dev = find(ty);
        if count == 0 {
            // I/O 장치 (블록 매핑 없음)
            match dev.map(|d| d.io) {
                Some(Io::Feature(f)) => {
                    self.set_feature(f, file);
                    return Ok(());
                }
                Some(Io::Silent) => return Ok(()),
                Some(k @ (Io::Kanji | Io::Jisyo)) if !file.is_empty() => {
                    if self.n_regions >= MAX_REGIONS {
                        return Err(ParseError::TooManyRegions);
                    }
                    self.regions[self.n_regions] = Region {
                        kind: if k == Io::Kanji { RegionType::Kanji } else { RegionType::Jisyo },
                        blue: ty,
                        file,
                        ..Region::default()
                    };
                    self.n_regions += 1;
                    return Ok(());
                }
                _ => {}
            }
            if ty != 84 {
                self.push_unsupported(ty);
            }
            return Ok(());
        }
        let is_full = dev.is_some_and(|d| d.full);
        if !(0..=3).contains(&slot) || !(0..=3).contains(&sub) || start < 0 || (!is_full && start + count > 8) {
            return Err(ParseError::OutOfRange(line));
        }
        if self.n_regions >= MAX_REGIONS {
            return Err(ParseError::TooManyRegions);
        }
        let mut r = Region {
            slot: slot as u8,
            sub: sub as u8,
            start: start as u8,
            count: count as u8,
            blue: ty,
            ..Region::default()
        };
        match dev.map_or(MN, |d| d.mem) {
            Mem::Region(t, feat) => {
                r.kind = t;
                if let Some(f) = feat {
                    self.set_feature(f, file);
                }
            }
            Mem::MapRam => {
                r.kind = RegionType::RamMapper;
                r.size_blocks = count as u16;
                r.start = 0;
                r.count = 8;
            }
            Mem::Audio => {
                self.set_feature(Df::Y8950, file);
                if file.is_empty() {
                    return Ok(());
                }
                r.kind = RegionType::RomNormal;
            }
            Mem::Cart(m, buf) => {
                r.kind = RegionType::Cart;
                r.cart_mapper = m;
                if is_full {
                    r.start = 0;
                    r.count = 8;
                }
                (r.cart_size, r.cart_fill) = cart_buf(buf, count);
            }
            MN => {
                // 아직 없는 장치: 빼고 실행 (9.0.23 PROF-05)
                self.unknown_at[slot as usize][sub as usize] = true;
                self.push_unsupported(ty);
                return Ok(());
            }
        }
        if r.kind == RegionType::Y8960 {
            // 뱅크 창은 늘 4000h~BFFFh. 롬 파일은 없어도 됨
            (r.start, r.count) = (2, 4);
            r.file = file;
        } else if !matches!(r.kind, RegionType::Ram | RegionType::RamMapper | RegionType::Pac)
            && !(r.kind == RegionType::Cart && r.cart_size != 0)
        {
            if file.is_empty() {
                return Err(ParseError::RomWithoutFile(line));
            }
            r.file = file;
        }
        let (rs, re) = (u32::from(r.start), u32::from(r.start) + u32::from(r.count));
        for o in self.regions() {
            if o.slot == r.slot && o.sub == r.sub && rs < u32::from(o.start) + u32::from(o.count) && u32::from(o.start) < re {
                return Err(ParseError::Overlap);
            }
        }
        self.regions[self.n_regions] = r;
        self.n_regions += 1;
        Ok(())
    }

    /// config.ini 글을 해석한다 (9.0.23 `profile_parse`).
    pub fn parse(text: &'a str) -> Result<Self, ParseError<'a>> {
        let mut p = Self::default();
        let mut section = "";
        for raw in text.split('\n') {
            // C: 줄은 511 바이트까지
            let line = cap(raw, 512);
            let b = line.trim_matches(|c: char| c.is_ascii() && is_space(c as u8));
            if b.is_empty() || b.starts_with(';') || b.starts_with('#') {
                continue;
            }
            if let Some(rest) = b.strip_prefix('[') {
                section = cap(rest.find(']').map_or(rest, |c| &rest[..c]), 64);
                continue;
            }
            if section == "Slots" {
                p.slot_line(b)?;
                continue;
            }
            let Some(eq) = b.find('=') else { continue };
            let key = b[..eq].trim_end_matches(|c: char| c.is_ascii() && is_space(c as u8));
            let val = b[eq + 1..].trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8));
            match section {
                "General" => match key {
                    "Id" => p.id = cap(val, 64),
                    "Manufacturer" => p.manufacturer = cap(val, 32),
                    "Model" => p.model = cap(val, 32),
                    "KeyLayout" => p.key_layout = cap(val, 16),
                    _ => {}
                },
                "Video" => match key {
                    "version" => p.vdp = cap(val, 16),
                    "vram size" => p.vram_kib = to_long(val) as i32,
                    _ => {}
                },
                "Subslotted Slots" => {
                    let k = key.as_bytes();
                    if k.len() == 6 && key.starts_with("slot ") && (b'0'..=b'3').contains(&k[5]) {
                        p.subslotted[usize::from(k[5] - b'0')] = to_long(val) as i32;
                    }
                }
                "External Slots" if key == "X86MSXCartSlots" => p.cart_exact = to_long(val) != 0,
                "External Slots" => {
                    let x = match key {
                        "slot A" => 0,
                        "slot B" => 1,
                        "slot C" => 2,
                        "slot D" => 3,
                        "slot E" => 4,
                        _ => usize::MAX,
                    };
                    if x != usize::MAX {
                        p.ext_slot[x] = to_long(val) as i32;
                        // C: 공백·'-'·숫자를 건너가다 처음 공백 다음 수가 서브슬롯
                        for (i, ch) in val.bytes().enumerate() {
                            if ch == b' ' {
                                p.ext_ss[x] = (to_long(&val[i + 1..]) & 3) as i32;
                                break;
                            }
                            if !(ch == b'-' || ch.is_ascii_digit()) {
                                break;
                            }
                        }
                    }
                }
                "CMOS" => match key {
                    "Enable CMOS" => p.cmos = to_long(val) as i32,
                    "Battery Backed" => p.cmos_battery = to_long(val) as i32,
                    _ => {}
                },
                "FDC" if key == "Count" => p.fdc_count = to_long(val) as i32,
                "CPU" if key == "Z80 Frequency" => p.z80_hz = to_long(val) as u32,
                "Board" if key == "type" => p.board = cap(val, 24),
                _ => {}
            }
        }
        if p.n_regions == 0 {
            return Err(ParseError::NoRegions);
        }
        Ok(p)
    }

    /// VDP 가 V99x8 계열인가 (9.0.23 `msx_setup`: `prof->vdp[0] == 'V'`)
    pub fn v99x8(&self) -> bool {
        self.vdp.starts_with('V')
    }
}

/// C `profile_cart_buf`: 파일 없이 만드는 카트리지의 (버퍼 크기, 채움 값)
fn cart_buf(b: Buf, count: i32) -> (u32, u8) {
    match b {
        Buf::ExtRam => ((if (2..=8).contains(&count) { count as u32 } else { 8 }) * 8192, 0),
        Buf::MegaRam => (((if count > 8 { count as u32 } else { 64 }) * 8192).min(1 << 20), 0xFF),
        Buf::Fixed(kb, fill) => (u32::from(kb) * 1024, fill),
    }
}

/// config.ini 형식 번호가 X86MSX 가 켜는 것인가 (9.0.23 `devcat_supported` — 머신 편집기 표시용)
pub fn type_supported(ty: i32) -> bool {
    find(ty).is_some_and(|d| d.io != Io::None || d.mem != MN)
}


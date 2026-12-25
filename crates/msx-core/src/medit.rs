// made in Kim.T.W. 수정일 : 2026-12-25
//! 머신 편집기 자료 (9.0.23 `kernel/medit.c`·`medit.h` 이식): blueMSX `config.ini` 를 읽어 고치고 다시 쓴다. 모르는 구역·키는 그대로 보존한다.
//!
//! 편집하는 키: `[General]` Id·Manufacturer·Model·System·KeyLayout, `[CMOS]`, `[Video]`, `[Subslotted Slots]`, `[External Slots]`, `[FDC]` Count, `[CPU]` Z80 Frequency,
//! `[Board]` type, `[Slots]`. 나머지는 `other` 에 원문 보존. 할당 없음(고정 상자). 형식 목록은 9.0.23 `src/devcat.c` 의 편집기 칸(이름·모양·고정 창)이다.

use crate::profile;

/// 슬롯 줄 수 한도 (9.0.23 `ME_SLOTS`)
pub const ME_SLOTS: usize = 64;
/// 편집하지 않는 구역 보존 상자 (9.0.23 `ME_OTHER`)
pub const ME_OTHER: usize = 2048;
const SEC_EXTRA: usize = 192;

/// 고정 길이 글 상자 (C 의 `char[N]` — 용량은 `N - 1` 바이트)
#[derive(Clone, Copy)]
pub struct FStr<const N: usize> {
    b: [u8; N],
    n: usize,
}

impl<const N: usize> FStr<N> {
    pub const fn new() -> Self {
        Self { b: [0; N], n: 0 }
    }
    /// 바이트열을 넣는다 (넘치면 `N - 1` 바이트에서 자름 — C `cpy` 와 같음)
    pub fn set_bytes(&mut self, s: &[u8]) {
        let n = s.len().min(N - 1);
        self.b[..n].copy_from_slice(&s[..n]);
        self.n = n;
    }
    pub fn set(&mut self, s: &str) {
        self.set_bytes(s.as_bytes());
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.b[..self.n]
    }
    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.b[..self.n]).unwrap_or("")
    }
    pub fn is_empty(&self) -> bool {
        self.n == 0
    }
}

impl<const N: usize> Default for FStr<N> {
    fn default() -> Self {
        Self::new()
    }
}

/// 슬롯 줄 하나
#[derive(Clone, Copy, Default)]
pub struct MeSlot {
    /// 기본 슬롯, 서브슬롯, 시작 블록(8 KiB), 블록 수, blueMSX 형식 번호
    pub ps: i32,
    pub ss: i32,
    pub start: i32,
    pub count: i32,
    pub ty: i32,
    /// ROM 경로 (USB 최상위 기준, 예: `Machines/MSX - .../bios.rom`)
    pub file: FStr<200>,
    /// 둘째 따옴표 값 (보존)
    pub extra: FStr<64>,
}

/// 기종 하나의 편집용 모양
#[derive(Clone)]
pub struct MeMachine {
    /// `[General] Id` = 폴더 이름
    pub name: FStr<96>,
    pub manufacturer: FStr<32>,
    pub model: FStr<32>,
    pub system: FStr<16>,
    pub keylayout: FStr<16>,
    pub board: FStr<24>,
    pub subslotted: [i32; 4],
    /// 외부 슬롯 A·B (C·D·E, -1 = 없음)
    pub ext_ps: [i32; 5],
    pub ext_ss: [i32; 5],
    /// 카트리지 1·2 를 A·B 자리 그대로 (`X86MSXCartSlots=1`, [`crate::profile::Profile::cart_exact`])
    pub cart_exact: bool,
    pub cmos: i32,
    pub battery: i32,
    /// TMS99x8A, TMS9929A, V9938, V9958
    pub vdp: FStr<16>,
    /// KiB
    pub vram: i32,
    /// 드라이브 수 (-1 = 키 없음)
    pub fdc: i32,
    pub z80hz: u32,
    pub r800hz: u32,
    pub slot: [MeSlot; ME_SLOTS],
    pub nslot: usize,
    other: [u8; ME_OTHER],
    other_n: usize,
    sec_extra: [[u8; SEC_EXTRA]; 9],
    sec_extra_n: [usize; 9],
}

impl MeMachine {
    /// 빈 기종 (읽기 전의 기본값: `me_parse` 가 시작할 때 채우는 것과 같음)
    pub fn new() -> Self {
        let mut vdp = FStr::new();
        vdp.set("TMS99x8A");
        Self {
            name: FStr::new(),
            manufacturer: FStr::new(),
            model: FStr::new(),
            system: FStr::new(),
            keylayout: FStr::new(),
            board: FStr::new(),
            subslotted: [0; 4],
            ext_ps: [1, 2, -1, -1, -1],
            ext_ss: [0; 5],
            cart_exact: false,
            cmos: 0,
            battery: 0,
            vdp,
            vram: 16,
            fdc: -1,
            z80hz: 3_579_545,
            r800hz: 0,
            slot: [MeSlot::default(); ME_SLOTS],
            nslot: 0,
            other: [0; ME_OTHER],
            other_n: 0,
            sec_extra: [[0; SEC_EXTRA]; 9],
            sec_extra_n: [0; 9],
        }
    }

    /// 보존한 모르는 구역 글 (원문)
    pub fn other(&self) -> &[u8] {
        &self.other[..self.other_n]
    }
}

impl Default for MeMachine {
    fn default() -> Self {
        Self::new()
    }
}

/// 읽은 config.ini 에 슬롯 줄이 하나도 없음 (읽은 내용은 남음)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoSlots;

/// 쓸 자리가 모자람
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TooSmall;

/// 형식의 편집기 모양 (9.0.23 `ME_K_*`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum K {
    /// 크기 고르는 RAM (8~64 KB)
    Ram,
    /// 크기 고정 RAM
    RamFix,
    /// 0000~FFFF, 크기 64 KB~4 MB
    MapRam,
    /// 파일 크기만큼
    Rom,
    /// 고정 창(win 블록)
    Win,
    /// 0000~FFFF
    Full,
    /// 파일 없는 메모리 장치
    NoFile,
    /// 메모리 없는 장치
    Dev,
    /// 메모리 없고 롬 파일 필요
    DevFile,
}

/// 형식 표의 한 줄: (번호, 이름, 모양, 고정 창 8 KiB 블록 수, 편집기 목록에서 숨김)
pub type TypeInfo = (i32, &'static str, K, u8, bool);

/// 9.0.23 `src/devcat.c` 표의 편집기 칸 (줄 순서 같음 — 머신 편집기 "형식" 목록 순서(blueMSX 2.8.2), 그 뒤에 편집기에 안 나오는 줄)
pub static TYPES: &[TypeInfo] = &[
    (23, "Normal RAM", K::Ram, 0, false),
    (93, "1kB Mirrored RAM", K::RamFix, 1, false),
    (111, "2kB Mirrored RAM", K::RamFix, 2, false),
    (22, "Mapped RAM", K::MapRam, 0, false),
    (69, "External RAM", K::MapRam, 0, false),
    (44, "MegaRAM", K::MapRam, 0, false),
    (20, "Normal ROM", K::Rom, 0, false),
    (66, "Normal + Cassette Patch", K::Rom, 0, false),
    (21, "Normal + Disk Patch", K::Rom, 0, false),
    (57, "TC8566AF Disk Controller", K::Win, 4, false),
    (143, "TC8566AF Turbo-R Disk Controller", K::Win, 4, false),
    (63, "Microsol Disk Controller", K::Win, 4, false),
    (64, "National Disk Controller", K::Win, 4, false),
    (65, "Philips Disk Controller", K::Win, 4, false),
    (67, "SVI-738 Disk Controller", K::Win, 4, false),
    (2, "MSXDOS 2", K::Win, 2, false),
    (98, "Beer IDE", K::Win, 2, false),
    (97, "GIDE", K::Dev, 0, false),
    (96, "Sunrise IDE", K::Full, 8, false),
    (135, "Gouda SCSI", K::Win, 2, false),
    (115, "MEGA-SCSI", K::Win, 4, false),
    (129, "WAVE-SCSI", K::Win, 4, false),
    (153, "Philips NMS1210 Serial Interface", K::Dev, 0, false),
    (101, "Philips NMS-8280 Digitizer", K::Dev, 0, false),
    (32, "S1985", K::Dev, 0, false),
    (58, "S1990", K::Dev, 0, false),
    (33, "F4 Device Normal", K::Dev, 0, false),
    (34, "F4 Device Inverted", K::Dev, 0, false),
    (59, "Turbo-R Timer", K::Dev, 0, false),
    (90, "Turbo-R Pause", K::Dev, 0, false),
    (84, "MSX Printer", K::Dev, 0, false),
    (43, "PAC (SRAM)", K::NoFile, 2, false),
    (16, "FMPAC (SRAM)", K::Win, 2, false),
    (87, "FMPAK", K::Win, 2, false),
    (88, "MSX-MIDI", K::Dev, 0, false),
    (78, "MSX Music", K::Win, 2, false),
    (207, "HRA! Y8960", K::Win, 4, false),
    (50, "MSX Audio", K::Win, 2, false),
    (80, "Y8950", K::Dev, 0, false),
    (79, "Moonsound", K::DevFile, 0, false),
    (60, "Turbo-R PCM Chip", K::Dev, 0, false),
    (106, "Yamaha SFG-01", K::Rom, 0, false),
    (105, "Yamaha SFG-05", K::Rom, 0, false),
    (147, "Joyrex PSG", K::Dev, 0, false),
    (148, "Opcode PSG", K::Dev, 0, false),
    (92, "GameReader", K::Dev, 0, false),
    (134, "NoWind USB", K::Win, 2, false),
    (110, "Obsonet", K::Win, 2, false),
    (146, "Yamaha Net", K::Dev, 0, false),
    (26, "Matsushita SRAM", K::Dev, 0, false),
    (141, "Panasonic DRAM", K::Rom, 0, false),
    (139, "Panasonic FM 8kB SRAM", K::Rom, 0, false),
    (142, "Panasonic WX 16kB SRAM", K::Rom, 0, false),
    (27, "Panasonic 16kB SRAM", K::Rom, 0, false),
    (68, "Panasonic 32kB SRAM", K::Rom, 0, false),
    (140, "Panasonic Modem", K::Rom, 0, false),
    (28, "Bunsetsu", K::Rom, 0, false),
    (29, "Jisyo", K::DevFile, 0, false),
    (24, "Kanji", K::DevFile, 0, false),
    (30, "Kanji12", K::DevFile, 0, false),
    (31, "National (SRAM)", K::Rom, 0, false),
    (77, "Sony HBI-55", K::Dev, 0, false),
    (102, "Sony HBI-V1 Digitizer", K::Dev, 0, false),
    (103, "SVI-727 80 Column Card", K::Dev, 0, false),
    (100, "Microsol VMX-80", K::Rom, 0, false),
    (104, "F&M Direct Assembler System", K::Rom, 0, false),
    (138, "Forte II", K::Rom, 0, false),
    (19, "Mirrored ROM", K::Full, 8, false),
    (42, "Normal 4000h", K::Rom, 0, false),
    (39, "Basic ROM", K::Rom, 0, false),
    (86, "Normal C000h", K::Rom, 0, false),
    (5, "ASCII 8", K::Win, 4, false),
    (8, "ASCII 8 (SRAM)", K::Win, 4, false),
    (6, "ASCII 16", K::Win, 4, false),
    (9, "ASCII 16 (SRAM)", K::Win, 4, false),
    (38, "Koei (SRAM)", K::Win, 4, false),
    (7, "Game Master 2 (SRAM)", K::Win, 4, false),
    (17, "Konami Generic", K::Win, 4, false),
    (91, "Konami Keyboard Master", K::Win, 4, false),
    (62, "Konami Majutsushi", K::Win, 4, false),
    (61, "Konami Synthesizer", K::Win, 4, false),
    (99, "Konami Word Pro", K::Win, 4, false),
    (4, "Konami", K::Win, 4, false),
    (3, "Konami SCC", K::Win, 4, false),
    (55, "SCC", K::NoFile, 4, false),
    (54, "SCC mirrored", K::Win, 4, false),
    (15, "SCC extended", K::Win, 4, false),
    (56, "SCC-I", K::NoFile, 4, false),
    (52, "The Snatcher", K::Win, 4, false),
    (53, "SD Snatcher", K::Win, 4, false),
    (136, "Manbow 2", K::Win, 4, false),
    (137, "Mega Flash Rom SCC", K::Win, 4, false),
    (125, "Ese-SCC", K::Win, 4, false),
    (120, "Ese-RAM", K::Win, 4, false),
    (11, "Cross Blaim", K::Win, 4, false),
    (40, "Halnote", K::Rom, 0, false),
    (12, "Harry Fox", K::Win, 4, false),
    (25, "Holy Quran", K::Win, 4, false),
    (145, "Jaleco Moero!! Nettou Yakyuu '88", K::Win, 4, false),
    (41, "Lode Runner", K::Win, 4, false),
    (144, "Matra INK", K::Win, 4, false),
    (10, "R-Type", K::Win, 4, false),
    (109, "Sony Playball", K::Win, 4, false),
    (18, "Super Pierrot", K::Win, 4, false),
    (13, "Zemina 80 in 1", K::Win, 4, false),
    (51, "Zemina 90 in 1", K::Win, 4, false),
    (14, "Zemina 126 in 1", K::Win, 4, false),
    (75, "SVI-328 Disk Controller", K::Dev, 0, false),
    (83, "SVI-328 Printer", K::Dev, 0, false),
    (85, "SVI-328 Serial Port", K::Dev, 0, false),
    (82, "SVI-328 80 Column Card", K::Dev, 0, false),
    (107, "SF-7000 IPL", K::Rom, 0, false),
    (159, "Matsushita SRAM (Turbo)", K::Dev, 0, true),
];

// ---------- 형식 (편집기 목록 = 표 앞쪽의 숨기지 않은 줄) ----------

/// 편집기에 보이는 형식 수
pub fn type_count() -> usize {
    TYPES.iter().take_while(|t| !t.4).count()
}

/// 편집기 목록 `i` 번째 형식
pub fn type_at(i: usize) -> Option<&'static TypeInfo> {
    TYPES[..type_count()].get(i)
}

/// 형식 번호 → 편집기 목록 번호
pub fn type_index(ty: i32) -> Option<usize> {
    TYPES[..type_count()].iter().position(|t| t.0 == ty)
}

pub fn type_info(ty: i32) -> Option<&'static TypeInfo> {
    type_index(ty).map(|i| &TYPES[i])
}

pub fn type_name(ty: i32) -> Option<&'static str> {
    type_info(ty).map(|t| t.1)
}

/// 블록 매핑이 없는 장치인가
pub fn type_io(ty: i32) -> bool {
    type_info(ty).is_some_and(|t| matches!(t.2, K::Dev | K::DevFile))
}

/// ROM 파일이 필요한 형식인가
pub fn type_rom(ty: i32) -> bool {
    type_info(ty).is_some_and(|t| matches!(t.2, K::Rom | K::Win | K::Full | K::DevFile)) && ty != 120
}

/// X86MSX 가 켜는 형식인가 (기종 불러오기 `profile` 과 같은 목록)
pub fn type_supported(ty: i32) -> bool {
    profile::type_supported(ty)
}

/// 이 형식의 메모리 창 크기 (8 KiB 블록). `count` = config.ini 의 블록 수
pub fn window(ty: i32, count: i32) -> i32 {
    match type_info(ty) {
        None => count.min(8),
        Some(t) => match t.2 {
            K::MapRam | K::Full => 8,
            K::Dev | K::DevFile => 0,
            K::Win | K::NoFile | K::RamFix => i32::from(t.3),
            _ => count.clamp(1, 8),
        },
    }
}

/// 고를 수 있는 크기 (RAM 종류만, 8 KiB 블록 수). `out` 에 담고 개수
pub fn size_options(ty: i32, out: &mut [i32]) -> usize {
    const RAM: [i32; 4] = [1, 2, 4, 8];
    const MAP: [i32; 7] = [8, 16, 32, 64, 128, 256, 512];
    let src: &[i32] = match type_info(ty).map(|t| t.2) {
        Some(K::Ram) => &RAM,
        Some(K::MapRam) => &MAP,
        _ => &[],
    };
    let n = src.len().min(out.len());
    out[..n].copy_from_slice(&src[..n]);
    n
}

// ---------- 읽기 ----------

const KNOWN: [&str; 9] = ["General", "CMOS", "Video", "Subslotted Slots", "External Slots", "FDC", "CPU", "Board", "Slots"];

fn is_sp(c: u8) -> bool {
    c == b' ' || c == b'\t' || c == b'\r'
}

/// 앞 공백을 건너뛴 위치
fn skip_sp(s: &[u8]) -> &[u8] {
    let n = s.iter().take_while(|&&c| is_sp(c)).count();
    &s[n..]
}

/// C `to_num`: 공백·부호·10진수 (그 밖은 멈춤)
fn to_num(s: &[u8]) -> i64 {
    let s = skip_sp(s);
    let (neg, s) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        _ => (false, s),
    };
    let mut v = 0i64;
    for &c in s {
        if !c.is_ascii_digit() {
            break;
        }
        v = v.wrapping_mul(10).wrapping_add(i64::from(c - b'0'));
    }
    if neg { -v } else { v }
}

/// C `rd_num`: 숫자 하나를 읽고 그 뒤를 돌려준다 (숫자가 아니면 `None`)
fn rd_num(s: &[u8]) -> Option<(i64, &[u8])> {
    let s = skip_sp(s);
    if !(s.first() == Some(&b'-') || s.first().is_some_and(u8::is_ascii_digit)) {
        return None;
    }
    let v = to_num(s);
    let mut i = 0;
    if s[0] == b'-' {
        i = 1;
    }
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    Some((v, &s[i..]))
}

fn find(s: &[u8], c: u8) -> Option<usize> {
    s.iter().position(|&x| x == c)
}

/// 출력 상자 (C `Out`): 가득 차면 `bad`
struct Out<'a> {
    p: &'a mut [u8],
    n: usize,
    bad: bool,
}

impl Out<'_> {
    fn put(&mut self, s: &[u8]) {
        for &c in s {
            if self.n + 1 < self.p.len() {
                self.p[self.n] = c;
                self.n += 1;
            } else {
                self.bad = true;
            }
        }
    }
    fn putn(&mut self, v: i64) {
        let mut t = [0u8; 24];
        let mut k = 0;
        let (neg, mut v) = (v < 0, v.unsigned_abs());
        loop {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
            if v == 0 {
                break;
            }
        }
        if neg {
            self.put(b"-");
        }
        while k > 0 {
            k -= 1;
            self.put(&t[k..k + 1]);
        }
    }
    fn kv(&mut self, k: &str, v: &[u8]) {
        self.put(k.as_bytes());
        self.put(b"=");
        self.put(v);
        self.put(b"\r\n");
    }
    fn kvn(&mut self, k: &str, v: i64) {
        self.put(k.as_bytes());
        self.put(b"=");
        self.putn(v);
        self.put(b"\r\n");
    }
}

impl MeMachine {
    fn add_extra(&mut self, k: usize, line: &[u8]) {
        let n = self.sec_extra_n[k];
        let l = line.len();
        if n + l + 3 >= SEC_EXTRA {
            return;
        }
        self.sec_extra[k][n..n + l].copy_from_slice(line);
        self.sec_extra[k][n + l] = b'\r';
        self.sec_extra[k][n + l + 1] = b'\n';
        self.sec_extra_n[k] = n + l + 2;
    }

    fn extra(&self, k: usize) -> &[u8] {
        &self.sec_extra[k][..self.sec_extra_n[k]]
    }

    /// config.ini 글을 읽는다 (9.0.23 `me_parse`). 슬롯 줄이 하나도 없으면 `Err(())` 이지만 읽은 내용은 `self` 에 남는다
    pub fn parse(&mut self, text: &[u8]) -> Result<(), NoSlots> {
        *self = MeMachine::new();
        let mut sec = FStr::<48>::new();
        let mut other_sec_written = false;
        let mut other = [0u8; ME_OTHER];
        let mut ot = Out { p: &mut other, n: 0, bad: false };
        let mut i = 0usize;
        while i < text.len() {
            let mut j = i;
            while j < text.len() && text[j] != b'\n' {
                j += 1;
            }
            let raw = &text[i..j];
            let raw = &raw[..raw.len().min(399)]; // 줄 상자 400
            i = j + 1;
            let b = skip_sp(raw);
            let mut e = b.len();
            while e > 0 && is_sp(b[e - 1]) {
                e -= 1;
            }
            let b = &b[..e];
            if b.is_empty() {
                continue;
            }
            if b[0] == b'[' {
                match find(b, b']') {
                    Some(c) => sec.set_bytes(&b[1..c]),
                    None => sec.set_bytes(&b[1..]),
                }
                other_sec_written = false;
                continue;
            }
            let secs = sec.as_str();
            let ki = KNOWN.iter().position(|k| *k == secs);
            let mut used = false;
            let is_comment = b[0] == b';' || b[0] == b'#';
            if secs == "Slots" && !is_comment {
                let mut v = [0i64; 5];
                let mut s = b;
                let mut ok = true;
                for slot in v.iter_mut() {
                    match rd_num(s) {
                        Some((x, rest)) => {
                            *slot = x;
                            s = rest;
                        }
                        None => {
                            ok = false;
                            break;
                        }
                    }
                }
                if ok && self.nslot < ME_SLOTS {
                    let q = &mut self.slot[self.nslot];
                    self.nslot += 1;
                    q.ps = v[0] as i32;
                    q.ss = v[1] as i32;
                    q.start = v[2] as i32;
                    q.count = v[3] as i32;
                    q.ty = v[4] as i32;
                    if let Some(a) = find(s, b'"')
                        && let Some(z) = find(&s[a + 1..], b'"')
                    {
                        let z = a + 1 + z;
                        q.file.set_bytes(&s[a + 1..z]);
                        let rest = &s[z + 1..];
                        if let Some(a2) = find(rest, b'"')
                            && let Some(z2) = find(&rest[a2 + 1..], b'"')
                        {
                            q.extra.set_bytes(&rest[a2 + 1..a2 + 1 + z2]);
                        }
                    }
                    used = true;
                }
            } else if !is_comment
                && let Some(eq) = find(b, b'=')
            {
                let mut ke = eq;
                while ke > 0 && is_sp(b[ke - 1]) {
                    ke -= 1;
                }
                let key = &b[..ke];
                let v = skip_sp(&b[eq + 1..]);
                used = true;
                match secs {
                    "General" => match key {
                        b"Id" => self.name.set_bytes(v),
                        b"Manufacturer" => self.manufacturer.set_bytes(v),
                        b"Model" => self.model.set_bytes(v),
                        b"System" => self.system.set_bytes(v),
                        b"KeyLayout" => self.keylayout.set_bytes(v),
                        _ => used = false,
                    },
                    "CMOS" => match key {
                        b"Enable CMOS" => self.cmos = to_num(v) as i32,
                        b"Battery Backed" => self.battery = to_num(v) as i32,
                        _ => used = false,
                    },
                    "Video" => match key {
                        b"version" => self.vdp.set_bytes(v),
                        b"vram size" => self.vram = to_num(v) as i32,
                        _ => used = false,
                    },
                    "Subslotted Slots" => {
                        if key.len() == 6 && key.starts_with(b"slot ") && (b'0'..=b'3').contains(&key[5]) {
                            self.subslotted[usize::from(key[5] - b'0')] = to_num(v) as i32;
                        } else {
                            used = false;
                        }
                    }
                    "External Slots" if key == b"X86MSXCartSlots" => self.cart_exact = to_num(v) != 0,
                    "External Slots" => {
                        let x = match key {
                            b"slot A" => Some(0),
                            b"slot B" => Some(1),
                            b"slot C" => Some(2),
                            b"slot D" => Some(3),
                            b"slot E" => Some(4),
                            _ => None,
                        };
                        match x {
                            Some(x) => {
                                if let Some((a, rest)) = rd_num(v) {
                                    self.ext_ps[x] = a as i32;
                                    if let Some((c, _)) = rd_num(rest) {
                                        self.ext_ss[x] = c as i32;
                                    }
                                }
                            }
                            None => used = false,
                        }
                    }
                    "FDC" => {
                        if key == b"Count" {
                            self.fdc = to_num(v) as i32;
                        } else {
                            used = false;
                        }
                    }
                    "CPU" => match key {
                        b"Z80 Frequency" => self.z80hz = to_num(v) as u32,
                        b"R800 Frequency" => self.r800hz = to_num(v) as u32,
                        _ => used = false,
                    },
                    "Board" => {
                        if key == b"type" {
                            self.board.set_bytes(v);
                        } else {
                            used = false;
                        }
                    }
                    _ => used = false,
                }
            }
            if !used {
                // 보존
                match ki {
                    Some(k) => self.add_extra(k, b),
                    None => {
                        if !other_sec_written {
                            ot.put(b"[");
                            ot.put(sec.as_bytes());
                            ot.put(b"]\r\n");
                            other_sec_written = true;
                        }
                        ot.put(b);
                        ot.put(b"\r\n");
                    }
                }
            }
        }
        let on = ot.n;
        self.other = other;
        self.other_n = on;
        if self.nslot > 0 { Ok(()) } else { Err(NoSlots) }
    }

    /// config.ini 글로 쓴다 (9.0.23 `me_write`). 쓴 길이 (모자라면 `Err`)
    pub fn write(&self, out: &mut [u8]) -> Result<usize, TooSmall> {
        let mut o = Out { p: out, n: 0, bad: false };
        o.put(b"[General]\r\n");
        o.kv("Id", self.name.as_bytes());
        if !self.manufacturer.is_empty() {
            o.kv("Manufacturer", self.manufacturer.as_bytes());
        }
        if !self.model.is_empty() {
            o.kv("Model", self.model.as_bytes());
        }
        if !self.system.is_empty() {
            o.kv("System", self.system.as_bytes());
        }
        if !self.keylayout.is_empty() {
            o.kv("KeyLayout", self.keylayout.as_bytes());
        }
        o.put(self.extra(0));
        o.put(b"\r\n[CMOS]\r\n");
        o.kvn("Enable CMOS", i64::from(self.cmos));
        o.kvn("Battery Backed", i64::from(self.battery));
        o.put(self.extra(1));
        o.put(b"\r\n[Video]\r\n");
        o.kv("version", self.vdp.as_bytes());
        o.put(b"vram size=");
        o.putn(i64::from(self.vram));
        o.put(b"kB\r\n");
        o.put(self.extra(2));
        o.put(b"\r\n[Subslotted Slots]\r\n");
        for (i, &v) in self.subslotted.iter().enumerate() {
            let k = [b's', b'l', b'o', b't', b' ', b'0' + i as u8];
            o.kvn(core::str::from_utf8(&k).unwrap_or("slot 0"), i64::from(v));
        }
        o.put(self.extra(3));
        o.put(b"\r\n[External Slots]\r\n");
        const KN: [&str; 5] = ["slot A=", "slot B=", "slot C=", "slot D=", "slot E="];
        for x in 0..5 {
            if x >= 2 && !(0..=3).contains(&self.ext_ps[x]) {
                continue; // C·D 는 있을 때만
            }
            o.put(KN[x].as_bytes());
            o.putn(i64::from(self.ext_ps[x]));
            o.put(b" ");
            o.putn(i64::from(self.ext_ss[x]));
            o.put(b"\r\n");
        }
        if self.cart_exact {
            o.kvn("X86MSXCartSlots", 1);
        }
        o.put(self.extra(4));
        if self.fdc >= 0 || self.sec_extra_n[5] > 0 {
            o.put(b"\r\n[FDC]\r\n");
            if self.fdc >= 0 {
                o.kvn("Count", i64::from(self.fdc));
            }
            o.put(self.extra(5));
        }
        o.put(b"\r\n[CPU]\r\n");
        o.put(b"Z80 Frequency=");
        o.putn(i64::from(self.z80hz));
        o.put(b"Hz\r\n");
        if self.r800hz != 0 {
            o.put(b"R800 Frequency=");
            o.putn(i64::from(self.r800hz));
            o.put(b"Hz\r\n");
        }
        o.put(self.extra(6));
        if !self.board.is_empty() || self.sec_extra_n[7] > 0 {
            o.put(b"\r\n[Board]\r\n");
            if !self.board.is_empty() {
                o.kv("type", self.board.as_bytes());
            }
            o.put(self.extra(7));
        }
        o.put(b"\r\n[Slots]\r\n");
        o.put(self.extra(8));
        for q in &self.slot[..self.nslot] {
            o.putn(i64::from(q.ps));
            o.put(b" ");
            o.putn(i64::from(q.ss));
            o.put(b" ");
            o.putn(i64::from(q.start));
            o.put(b" ");
            o.putn(i64::from(q.count));
            o.put(b" ");
            o.putn(i64::from(q.ty));
            o.put(b" \"");
            o.put(q.file.as_bytes());
            o.put(b"\" \"");
            o.put(q.extra.as_bytes());
            o.put(b"\"\r\n");
        }
        if self.other_n > 0 {
            o.put(b"\r\n");
            o.put(&self.other[..self.other_n]);
        }
        if o.bad {
            return Err(TooSmall);
        }
        let n = o.n;
        if n < out.len() {
            out[n] = 0;
        }
        Ok(n)
    }
}

// ---------- 검사 ----------

/// 저장 전 검사에서 나온 문제 한 건 (9.0.23 `me_check` 의 문구 한 줄)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    /// 이름이 비어 있음
    Name,
    /// 이름에 못 쓰는 글자
    NameChar,
    /// n 번째 줄(1부터): 롬 파일을 안 골랐음
    NoFile(i32),
    /// n 번째 줄: 슬롯·주소 범위
    Range(i32),
    /// n 번째 줄: 확장하지 않은 슬롯의 서브슬롯
    NotSub(i32),
    /// n 번째 줄과 주소가 겹침 (n = 겹치는 앞 줄)
    Overlap(i32),
    /// n 번째 줄: 롬 파일이 USB 에 없음
    Missing(i32),
    NoRam,
    Vdp,
    ExtSlot,
}

impl MeMachine {
    /// 저장 전 검사 (9.0.23 `me_check`). `exists(경로)` 가 파일이 있으면 `true`(`None` 이면 파일 검사 생략). 문제를 `out` 에 담고 **전체 문제 수**(`out` 이 모자라면 넘친 것도 셈)
    pub fn check(&self, mut exists: Option<&mut dyn FnMut(&str) -> bool>, out: &mut [Problem]) -> usize {
        let mut n = 0usize;
        let mut add = |p: Problem, n: &mut usize| {
            if *n < out.len() {
                out[*n] = p;
            }
            *n += 1;
        };
        if self.name.is_empty() {
            add(Problem::Name, &mut n);
        }
        if self.name.as_bytes().iter().any(|&c| matches!(c, b'\\' | b'/' | b':' | b'*' | b'?' | b'"' | b'<' | b'>' | b'|')) {
            add(Problem::NameChar, &mut n);
        }
        let mut ram = false;
        for (i, q) in self.slot[..self.nslot].iter().enumerate() {
            let line = (i + 1) as i32;
            if matches!(q.ty, 23 | 22 | 69) {
                ram = true;
            }
            let qw = window(q.ty, q.count);
            if qw == 0 || q.count == 0 {
                // I/O 장치
                if type_rom(q.ty) && q.file.is_empty() {
                    add(Problem::NoFile(line), &mut n);
                }
                continue;
            }
            if !(0..=3).contains(&q.ps) || !(0..=3).contains(&q.ss) {
                add(Problem::Range(line), &mut n);
                continue;
            }
            if q.ss != 0 && self.subslotted[q.ps as usize] == 0 {
                add(Problem::NotSub(line), &mut n);
            }
            let qs = if qw == 8 { 0 } else { q.start };
            if qs < 0 || qs + qw > 8 {
                add(Problem::Range(line), &mut n);
            }
            for (k, r) in self.slot[..i].iter().enumerate() {
                let rw = window(r.ty, r.count);
                if rw == 0 || r.count == 0 {
                    continue;
                }
                let rs = if rw == 8 { 0 } else { r.start };
                if r.ps == q.ps && (r.ss == q.ss || self.subslotted[q.ps as usize] == 0) && qs < rs + rw && rs < qs + qw {
                    add(Problem::Overlap((k + 1) as i32), &mut n);
                    break;
                }
            }
            if type_rom(q.ty) {
                if q.file.is_empty() {
                    add(Problem::NoFile(line), &mut n);
                } else if let Some(ex) = exists.as_deref_mut()
                    && !ex(q.file.as_str())
                {
                    add(Problem::Missing(line), &mut n);
                }
            }
        }
        if !ram {
            add(Problem::NoRam, &mut n);
        }
        let v = self.vdp.as_str();
        if !["TMS99x8A", "TMS9929A", "TMS9918A", "V9938", "V9958", "V9968"].contains(&v) {
            add(Problem::Vdp, &mut n);
        }
        for (x, &ps) in self.ext_ps.iter().enumerate() {
            if (x < 2 || ps != -1) && !(0..=3).contains(&ps) {
                add(Problem::ExtSlot, &mut n);
            }
        }
        n
    }
}

